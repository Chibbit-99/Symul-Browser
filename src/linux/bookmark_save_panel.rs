//! Optional native first-bookmark consent UI. Never shares preview authority.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};

use cef::*;
use symul_bookmark_store::linux_read::OwnedBookmarkDirectory;
use symul_chrome::TabId;

use super::{
    appearance::ChromeAppearance,
    bookmark_create_intent::{Capture, CreateReview, PresentedReview, ReviewId},
    bookmark_create_worker::{SaveStatus, SaveWorker},
    tabs::Tabs,
    window_lifetime::WindowId,
};

pub(super) type SiteCapture = Capture<WindowId, TabId>;

pub(super) enum Selection {
    Chosen(OwnedBookmarkDirectory),
    Unavailable,
}

impl Selection {
    /// Explicit host-only argv, already consumed after the CEF browser
    /// sentinel. The path is not retained or forwarded after this open.
    pub(super) fn open(path: PathBuf) -> Self {
        match OwnedBookmarkDirectory::open(&path) {
            Ok(directory) => Self::Chosen(directory),
            Err(_) => Self::Unavailable,
        }
    }
}

pub(super) struct Flow {
    review: RefCell<Option<CreateReview<WindowId, TabId, OwnedBookmarkDirectory>>>,
    worker: RefCell<Option<SaveWorker>>,
}

impl Flow {
    pub(super) fn new(owner: WindowId, selection: Selection) -> Self {
        Self {
            review: RefCell::new(match selection {
                Selection::Chosen(directory) => Some(CreateReview::new(owner, directory)),
                Selection::Unavailable => None,
            }),
            worker: RefCell::new(Some(SaveWorker::default())),
        }
    }

    pub(super) fn status(&self) -> SaveStatus {
        let Ok(review) = self.review.try_borrow() else {
            return SaveStatus::Pending;
        };
        if review.is_none() {
            return SaveStatus::UnavailableBeforeStart;
        }
        drop(review);
        match self.worker.try_borrow_mut() {
            Ok(mut worker) => worker
                .as_mut()
                .map_or(SaveStatus::Unverified, SaveWorker::poll),
            Err(_) => SaveStatus::Pending,
        }
    }

    pub(super) fn begin(&self, source: SiteCapture) -> Option<PresentedReview> {
        if self.status() != SaveStatus::Idle {
            return None;
        }
        self.review.try_borrow_mut().ok()?.as_mut()?.begin(source)
    }

    pub(super) fn revoke(&self) {
        if let Ok(mut review) = self.review.try_borrow_mut()
            && let Some(review) = review.as_mut()
        {
            review.revoke();
        }
    }

    pub(super) fn confirm(&self, id: ReviewId, current: Option<SiteCapture>) -> Option<SaveStatus> {
        let mut worker = self.worker.try_borrow_mut().ok()?;
        let worker = worker.as_mut()?;
        if worker.poll() != SaveStatus::Idle {
            return None;
        }
        let request = self
            .review
            .try_borrow_mut()
            .ok()?
            .as_mut()?
            .confirm(id, current)?;
        if !worker.submit(request) {
            return None;
        }
        Some(worker.poll())
    }

    pub(super) fn close(&self) {
        self.review.borrow_mut().take();
        if let Some(worker) = self.worker.borrow_mut().take() {
            // Destruction is never conditioned on an outcome and never joins.
            let _ = worker.close();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Review,
    Confirm(ReviewId),
    Cancel,
}

#[derive(Clone)]
struct BoundConfirm {
    id: ReviewId,
    button: LabelButton,
}

#[derive(Clone)]
pub(super) struct SavePanel {
    root: Panel,
    actions: Panel,
    review_button: LabelButton,
    confirm: Rc<RefCell<Option<BoundConfirm>>>,
    confirm_on_stack: Rc<Cell<bool>>,
    tabs: Weak<Tabs>,
    cancel_button: LabelButton,
    status_line: LabelButton,
    host_line: LabelButton,
    transport_line: LabelButton,
    notice_line: LabelButton,
    review: Rc<Cell<Option<ReviewId>>>,
}

impl SavePanel {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Self> {
        let root = panel_create(None)?;
        root.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                bottom: 3,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let actions = panel_create(None)?;
        actions.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            ..BoxLayoutSettings::default()
        }))?;
        let action = |command, text: &str| {
            let mut delegate = SaveButton::new(tabs.clone(), command);
            let control = label_button_create(Some(&mut delegate), Some(&CefString::from(text)))?;
            control.set_focusable(1);
            control.set_accessible_name(Some(&CefString::from(text)));
            Some(control)
        };
        let review_button = action(Action::Review, "Review first bookmark")?;
        let cancel_button = action(Action::Cancel, "Cancel review")?;
        let status_line = passive()?;
        let host_line = passive()?;
        let transport_line = passive()?;
        let notice_line = passive()?;
        for label in [
            &review_button,
            &status_line,
            &host_line,
            &transport_line,
            &notice_line,
        ] {
            root.add_child_view(Some(&mut View::from(label)));
        }
        actions.add_child_view(Some(&mut View::from(&cancel_button)));
        root.add_child_view(Some(&mut View::from(&actions)));
        let panel = Self {
            root,
            actions,
            review_button,
            confirm: Rc::new(RefCell::new(None)),
            confirm_on_stack: Rc::new(Cell::new(false)),
            tabs,
            cancel_button,
            status_line,
            host_line,
            transport_line,
            notice_line,
            review: Rc::new(Cell::new(None)),
        };
        panel.clear_review();
        set_line(&panel.status_line, None);
        panel.root.set_visible(0);
        Some(panel)
    }

    pub(super) fn attach(&self, menu: &Panel) {
        menu.add_child_view(Some(&mut View::from(&self.root)));
    }

    fn owns(&self, window: &Window, menu: &Panel) -> bool {
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && self.root.is_valid() != 0
            && self
                .root
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(menu)))
            && menu
                .window()
                .is_some_and(|own| same(&View::from(&own), &View::from(window)))
    }

    pub(super) fn accepts(
        &self,
        window: &Window,
        menu: &Panel,
        source: &Button,
        action: Action,
    ) -> bool {
        let (control, parent) = match action {
            Action::Review => (self.review_button.clone(), &self.root),
            Action::Confirm(id) => {
                let Some(button) = self.current_confirm(id) else {
                    return false;
                };
                (button, &self.actions)
            }
            Action::Cancel => (self.cancel_button.clone(), &self.actions),
        };
        self.owns(window, menu)
            && window.is_active() != 0
            && window.is_closed() == 0
            && menu.is_drawn() != 0
            && self.root.is_drawn() != 0
            && source.is_valid() != 0
            && source.is_drawn() != 0
            && source.is_enabled() != 0
            && same(&View::from(&control), &View::from(source))
            && source
                .parent_view()
                .is_some_and(|actual| same(&actual, &View::from(parent)))
            && (!matches!(action, Action::Confirm(_)) || self.review_drawn(window))
    }

    fn current_confirm(&self, id: ReviewId) -> Option<LabelButton> {
        if self.review.get() != Some(id) {
            return None;
        }
        let confirmation = self.confirm.try_borrow().ok()?;
        let confirmation = confirmation
            .as_ref()
            .filter(|confirmation| confirmation.id == id)?;
        Some(confirmation.button.clone())
    }

    fn review_drawn(&self, window: &Window) -> bool {
        let Some(confirm) = self.review.get().and_then(|id| self.current_confirm(id)) else {
            return false;
        };
        let client = window.client_area_bounds_in_screen();
        [
            &self.host_line,
            &self.transport_line,
            &self.notice_line,
            &confirm,
            &self.cancel_button,
        ]
        .into_iter()
        .all(|control| {
            let bounds = control.bounds_in_screen();
            let preferred = control.preferred_size();
            control.is_drawn() != 0
                && preferred.width > 0
                && preferred.height > 0
                && bounds.width >= preferred.width
                && bounds.height >= preferred.height
                && bounds.x >= client.x
                && bounds.y >= client.y
                && bounds.x.saturating_add(bounds.width) <= client.x.saturating_add(client.width)
                && bounds.y.saturating_add(bounds.height) <= client.y.saturating_add(client.height)
        })
    }

    pub(super) fn shown_review(&self) -> Option<ReviewId> {
        self.review.get()
    }

    pub(super) fn clear(&self, window: &Window, menu: &Panel, hide: bool) -> bool {
        if !self.owns(window, menu) {
            return false;
        }
        let was_visible = self.review.get().is_some() || self.actions.is_visible() != 0;
        self.clear_review();
        if hide {
            set_line(&self.status_line, None);
            self.root.set_visible(0);
        } else if was_visible {
            self.review_button.set_enabled(1);
            set_line(&self.status_line, None);
        }
        was_visible
    }

    fn clear_review(&self) {
        self.review.set(None);
        let retired = self.confirm.borrow().clone();
        if let Some(retired) = retired {
            retired.button.set_enabled(0);
            retired.button.set_visible(0);
        }
        self.cancel_button.set_enabled(0);
        self.actions.set_visible(0);
        for caption in [&self.host_line, &self.transport_line, &self.notice_line] {
            set_line(caption, None);
        }
    }

    pub(super) fn show_status(&self, status: SaveStatus) {
        let caption = match status {
            SaveStatus::Idle => None,
            SaveStatus::Pending => Some("Creating. Reopen Menu to check."),
            SaveStatus::CreatedAndSynced => Some("Bookmark created."),
            SaveStatus::CreatedDirectorySyncUnconfirmed => Some("Created; disk sync unverified."),
            SaveStatus::RefusedBeforeCommit => Some("Not created. No overwrite."),
            SaveStatus::CancelledBeforeStart => Some("Cancelled before creation."),
            SaveStatus::UnavailableBeforeStart => Some("Bookmark creation unavailable."),
            SaveStatus::Unverified => Some("Creation result unverified."),
        };
        self.clear_review();
        self.review_button
            .set_enabled(i32::from(status == SaveStatus::Idle));
        set_line(&self.status_line, caption);
        self.root.set_visible(1);
    }

    pub(super) fn unavailable_source(&self) {
        self.clear_review();
        self.review_button.set_enabled(1);
        set_line(&self.status_line, Some("Open a site root to review."));
    }

    fn attach_fresh_confirm(&self, id: ReviewId) -> Option<LabelButton> {
        // Review is a separate native control. Never remove a Confirm View
        // while one of its delegates remains on the CEF callback stack.
        if self.confirm_on_stack.get() {
            return None;
        }
        let retired = self.confirm.try_borrow_mut().ok()?.take();
        if let Some(retired) = retired {
            let mut old = View::from(&retired.button);
            if old
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(&self.actions)))
            {
                self.actions.remove_child_view(Some(&mut old));
                if old
                    .parent_view()
                    .is_some_and(|parent| same(&parent, &View::from(&self.actions)))
                {
                    *self.confirm.try_borrow_mut().ok()? = Some(retired);
                    return None;
                }
            }
        }
        if self.actions.child_view_count() != 1
            || !self
                .actions
                .child_view_at(0)
                .is_some_and(|view| same(&view, &View::from(&self.cancel_button)))
        {
            return None;
        }
        let mut delegate =
            ConfirmButton::new(self.tabs.clone(), id, Rc::downgrade(&self.confirm_on_stack));
        let text = CefString::from("Create bookmark");
        let button = label_button_create(Some(&mut delegate), Some(&text))?;
        button.set_focusable(1);
        button.set_accessible_name(Some(&text));
        button.set_enabled(0);
        *self.confirm.try_borrow_mut().ok()? = Some(BoundConfirm {
            id,
            button: button.clone(),
        });
        self.actions
            .add_child_view_at(Some(&mut View::from(&button)), 0);
        (self.actions.child_view_count() == 2
            && self
                .actions
                .child_view_at(0)
                .is_some_and(|view| same(&view, &View::from(&button)))
            && self
                .actions
                .child_view_at(1)
                .is_some_and(|view| same(&view, &View::from(&self.cancel_button))))
        .then_some(button)
    }

    pub(super) fn show_review(&self, window: &Window, view: PresentedReview) -> bool {
        self.clear_review();
        let Some(confirm) = self.attach_fresh_confirm(view.id) else {
            set_line(&self.status_line, Some("Reopen Menu to review."));
            return false;
        };
        set_line(&self.status_line, None);
        set_line(&self.host_line, Some(&format!("Site: {}", view.host)));
        let transport = if view.secure { "HTTPS" } else { "HTTP" };
        set_line(
            &self.transport_line,
            Some(&format!("{transport}, port {}", view.port)),
        );
        set_line(
            &self.notice_line,
            Some("Closing early can leave the result unknown."),
        );
        self.actions.set_visible(1);
        let area = window.client_area_bounds_in_screen();
        let text_fits = [&self.host_line, &self.transport_line, &self.notice_line]
            .iter()
            .all(|label| {
                let preferred = label.preferred_size();
                preferred.width > 0 && preferred.width <= area.width.saturating_sub(16)
            });
        let actions_fit = confirm
            .preferred_size()
            .width
            .saturating_add(self.cancel_button.preferred_size().width)
            .saturating_add(22)
            <= area.width;
        if !text_fits || !actions_fit || area.height < 330 || area.width < 320 {
            self.clear_review();
            self.review_button.set_enabled(1);
            set_line(
                &self.status_line,
                Some(if area.height < 330 {
                    "Make the window taller to review."
                } else {
                    "Widen the window to review."
                }),
            );
            return false;
        }
        self.review.set(Some(view.id));
        self.review_button.set_enabled(0);
        self.cancel_button.set_enabled(1);
        confirm.set_enabled(1);
        true
    }

    pub(super) fn focus_cancel(&self, window: &Window) -> bool {
        if self.review.get().is_none() || !self.review_drawn(window) {
            self.clear_review();
            self.review_button.set_enabled(1);
            set_line(&self.status_line, Some("Resize the window to review."));
            return false;
        }
        self.cancel_button.request_focus();
        true
    }

    pub(super) fn focus_review(&self) {
        self.review_button.request_focus();
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance) {
        appearance.apply_tab_strip(&self.root);
        appearance.apply_tab_strip(&self.actions);
        for control in [&self.review_button, &self.cancel_button] {
            appearance.apply_tab(control, false);
        }
        let confirmation = self.confirm.borrow().clone();
        if let Some(confirmation) = confirmation {
            appearance.apply_tab(&confirmation.button, false);
        }
        let light = ((self.root.background_color() >> 16) & 0xff) >= 128;
        let text = if light { 0xff252138 } else { 0xfff3effe };
        for caption in [
            &self.status_line,
            &self.host_line,
            &self.transport_line,
            &self.notice_line,
        ] {
            appearance.apply_tab(caption, false);
            caption.set_text_color(ButtonState::DISABLED, text);
        }
    }
}

fn same(a: &View, b: &View) -> bool {
    a.is_valid() != 0 && b.is_valid() != 0 && a.is_same(Some(&mut b.clone())) != 0
}

fn passive() -> Option<LabelButton> {
    let mut delegate = SaveText::new();
    let label = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
    label.set_horizontal_alignment(HorizontalAlignment::LEFT);
    label.set_focusable(0);
    label.set_enabled(0);
    Some(label)
}

fn set_line(label: &LabelButton, value: Option<&str>) {
    let text = CefString::from(value.unwrap_or_default());
    label.set_text(Some(&text));
    label.set_accessible_name(Some(&text));
    label.set_visible(i32::from(value.is_some()));
}

wrap_button_delegate! {
    struct SaveButton {
        tabs: Weak<Tabs>,
        action: Action,
    }
    impl ViewDelegate {}
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if currently_on(ThreadId::UI) != 0 && let Some(window) = button.window() {
                tabs.bookmark_create_action(&window, button, self.action);
            }
        }
    }
}

struct ConfirmDispatch(Rc<Cell<bool>>);

impl ConfirmDispatch {
    fn enter(guard: Weak<Cell<bool>>) -> Option<Self> {
        let guard = guard.upgrade()?;
        if guard.replace(true) {
            return None;
        }
        Some(Self(guard))
    }
}

impl Drop for ConfirmDispatch {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

wrap_button_delegate! {
    struct ConfirmButton {
        tabs: Weak<Tabs>,
        review: ReviewId,
        dispatching: Weak<Cell<bool>>,
    }
    impl ViewDelegate {}
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(_dispatch) = ConfirmDispatch::enter(self.dispatching.clone()) else { return };
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if let Some(window) = button.window() {
                tabs.bookmark_create_action(&window, button, Action::Confirm(self.review));
            }
        }
    }
}

wrap_button_delegate! {
    struct SaveText {}
    impl ViewDelegate {}
    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_confirm_removal_can_wait_for_the_outer_native_callback() {
        let flag = Rc::new(Cell::new(false));
        let outer = ConfirmDispatch::enter(Rc::downgrade(&flag)).unwrap();
        assert!(ConfirmDispatch::enter(Rc::downgrade(&flag)).is_none());
        assert!(flag.get());
        drop(outer);
        assert!(!flag.get());
        assert!(ConfirmDispatch::enter(Rc::downgrade(&flag)).is_some());
    }

    #[test]
    fn invalid_empty_choice_is_unavailable_without_a_native_or_disk_operation() {
        assert!(matches!(
            Selection::open(PathBuf::new()),
            Selection::Unavailable
        ));
    }
}
