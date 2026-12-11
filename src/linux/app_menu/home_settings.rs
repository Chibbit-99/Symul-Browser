//! Native, session-only Home settings. Nothing in this panel loads a page.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul::launch::{MAX_HOME_ADDRESS_BYTES, home_web_url, start_page};

use super::{BUTTON_HEIGHT, ChromeAppearance, PANEL_ID, Tabs};
use crate::linux::{navigation::ACTIVE_VIEW_ID, tabs::ToolbarReceipt};

const WIDTH: i32 = 120;
const CLIENT_MIN_WIDTH: i32 = 720;
const CLIENT_MIN_HEIGHT: i32 = 480;
const KEY_ENTER: i32 = 13;

#[derive(Clone)]
pub(super) struct HomeSettings(Rc<Driver>);

struct Driver {
    tabs: Weak<Tabs>,
    menu: Panel,
    row: Panel,
    trigger: OnceCell<LabelButton>,
    appearance: ChromeAppearance,
    draft: RefCell<Option<Rc<Draft>>>,
}

struct Draft {
    panel: Panel,
    field: Textfield,
    status: LabelButton,
    actions: Panel,
    buttons: [LabelButton; 4],
    id: Rc<()>,
    receipt: (ToolbarReceipt, u64),
    revision: Cell<u64>,
    pending: Cell<bool>,
}

#[derive(Clone, Copy)]
enum Action {
    Apply,
    Start,
    Cancel,
    RestoreSaved,
}

impl Action {
    const fn index(self) -> usize {
        match self {
            Self::Apply => 0,
            Self::Start => 1,
            Self::Cancel => 2,
            Self::RestoreSaved => 3,
        }
    }
}

impl HomeSettings {
    pub(super) fn build(
        tabs: Weak<Tabs>,
        menu: &Panel,
        row: &Panel,
        appearance: ChromeAppearance,
    ) -> Option<Self> {
        let driver = Rc::new(Driver {
            tabs,
            menu: menu.clone(),
            row: row.clone(),
            trigger: OnceCell::new(),
            appearance,
            draft: RefCell::new(None),
        });
        let mut delegate = Trigger::new(Rc::downgrade(&driver));
        let title = CefString::from("Home settings");
        let trigger = label_button_create(Some(&mut delegate), Some(&title))?;
        trigger.set_accessible_name(Some(&title));
        trigger.set_focusable(1);
        trigger.set_enabled(0);
        trigger.set_visible(0);
        appearance.apply_tab(&trigger, false);
        row.add_child_view(Some(&mut View::from(&trigger)));
        driver.trigger.set(trigger).ok()?;
        Some(Self(driver))
    }

    pub(super) fn draft_open(&self) -> bool {
        self.0.draft.borrow().is_some()
    }

    pub(super) fn live(&self, window: &Window) -> bool {
        self.0.current_draft(window).is_some()
    }

    pub(super) fn sync_trigger(&self, window: &Window) -> bool {
        let Some(trigger) = self.0.trigger.get() else {
            return false;
        };
        let shown = i32::from(self.0.owner(window).is_some());
        if trigger.is_visible() == shown && trigger.is_enabled() == shown {
            return false;
        }
        trigger.set_enabled(shown);
        trigger.set_visible(shown);
        true
    }

    pub(super) fn reset(&self, window: &Window) {
        self.0.reset(window);
    }
}

fn same(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn child(view: &View, parent: &View) -> bool {
    view.parent_view()
        .is_some_and(|actual| same(&actual, parent))
}

impl Driver {
    fn owner(&self, window: &Window) -> Option<(ToolbarReceipt, u64)> {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || self.menu.is_visible() == 0
        {
            return None;
        }
        let client = window.client_area_bounds_in_screen();
        if client.width < CLIENT_MIN_WIDTH || client.height < CLIENT_MIN_HEIGHT {
            return None;
        }
        let menu = View::from(&self.menu);
        if !same(&window.view_for_id(PANEL_ID)?, &menu)
            || !self
                .menu
                .window()
                .is_some_and(|actual| same(&View::from(&actual), &View::from(window)))
        {
            return None;
        }
        self.tabs.upgrade()?.home_settings_source(window)
    }

    fn current_draft(&self, window: &Window) -> Option<Rc<Draft>> {
        let draft = self.draft.try_borrow().ok()?.clone()?;
        if self.owner(window)? != draft.receipt
            || draft.panel.is_drawn() == 0
            || !child(&View::from(&draft.panel), &View::from(&self.menu))
        {
            return None;
        }
        Some(draft)
    }

    fn action_draft(
        &self,
        window: &Window,
        source: &View,
        id: &Rc<()>,
        action: Action,
    ) -> Option<Rc<Draft>> {
        let draft = self.current_draft(window)?;
        if !Rc::ptr_eq(id, &draft.id)
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || !same(source, &View::from(&draft.buttons[action.index()]))
            || !child(source, &View::from(&draft.actions))
            || !child(&View::from(&draft.actions), &View::from(&draft.panel))
            || !child(&View::from(&draft.field), &View::from(&draft.panel))
        {
            return None;
        }
        Some(draft)
    }

    fn saved_address(
        &self,
        window: &Window,
        receipt: (ToolbarReceipt, u64),
    ) -> Option<Option<url::Url>> {
        if self.owner(window)? != receipt {
            return None;
        }
        let browser = window
            .view_for_id(ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        let destination = self
            .tabs
            .upgrade()?
            .owned_home_destination(window, browser.identifier())?;
        if self.owner(window)? != receipt {
            return None;
        }
        if destination == start_page() {
            Some(None)
        } else {
            home_web_url(&destination).map(Some)
        }
    }

    fn show(self: &Rc<Self>, window: &Window, source: &Button) {
        let Some(receipt) = self.owner(window) else {
            return;
        };
        let Some(trigger) = self.trigger.get() else {
            return;
        };
        let control = View::from(source);
        if !same(&control, &View::from(trigger))
            || source.is_enabled() == 0
            || source.is_drawn() == 0
            || self.menu.is_drawn() == 0
            || !child(&control, &View::from(&self.row))
            || !child(&View::from(&self.row), &View::from(&self.menu))
        {
            return;
        }
        if let Some(open) = self.current_draft(window) {
            open.field.request_focus();
            return;
        }
        if self.draft.borrow().is_some() {
            return;
        }
        // Do not stack on top of very tall separately expanded previews.
        let available = window.client_area_bounds_in_screen().height;
        if self.menu.bounds().height.saturating_add(168) > available {
            return;
        }
        let Some(saved_address) = self.saved_address(window, receipt) else {
            return;
        };
        let Some(draft) = self.build_draft(receipt, saved_address.as_ref()) else {
            return;
        };
        if self.owner(window) != Some(receipt) || self.draft.borrow().is_some() {
            return;
        }
        self.draft.replace(Some(Rc::clone(&draft)));
        self.menu
            .add_child_view(Some(&mut View::from(&draft.panel)));
        window.layout();
        if self
            .current_draft(window)
            .is_some_and(|open| Rc::ptr_eq(&open, &draft))
        {
            draft.field.request_focus();
            if saved_address.is_some()
                && draft.field.has_focus() != 0
                && self
                    .current_draft(window)
                    .is_some_and(|open| Rc::ptr_eq(&open, &draft))
            {
                draft.field.select_all(0);
            }
        }
    }

    fn build_draft(
        self: &Rc<Self>,
        receipt: (ToolbarReceipt, u64),
        saved_address: Option<&url::Url>,
    ) -> Option<Rc<Draft>> {
        let panel = panel_create(None)?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 4,
            inside_border_insets: Insets {
                top: 4,
                left: 8,
                right: 8,
                bottom: 4,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        self.appearance.apply_tab_strip(&panel);
        let status = self.status(if saved_address.is_some() {
            "Home settings · This window only"
        } else {
            "Home settings · Offline Start for this window"
        })?;
        panel.add_child_view(Some(&mut View::from(&status)));
        let id = Rc::new(());
        let mut editor = Editor::new(Rc::downgrade(self), Rc::clone(&id));
        let field = textfield_create(Some(&mut editor))?;
        field.set_accessible_name(Some(&CefString::from("Home address for this window only")));
        field.set_placeholder_text(Some(&CefString::from("https://example.com")));
        field.set_focusable(1);
        if let Some(address) = saved_address {
            field.set_text(Some(&CefString::from(address.as_str())));
        }
        panel.add_child_view(Some(&mut View::from(&field)));

        let actions = panel_create(None)?;
        actions.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            ..BoxLayoutSettings::default()
        }))?;
        self.appearance.apply_tab_strip(&actions);
        let action = |what, caption| {
            let mut delegate = DraftButton::new(Rc::downgrade(self), Rc::clone(&id), what);
            let label = CefString::from(caption);
            let item = label_button_create(Some(&mut delegate), Some(&label))?;
            item.set_accessible_name(Some(&label));
            item.set_focusable(1);
            self.appearance.apply_tab(&item, false);
            actions.add_child_view(Some(&mut View::from(&item)));
            Some(item)
        };
        let buttons = [
            action(Action::Apply, "Apply Home")?,
            action(Action::Start, "Use Start")?,
            action(Action::Cancel, "Cancel")?,
            // Appending preserves the existing Apply, Use Start and Cancel
            // focus positions. Including gaps and insets the row uses 458 DIP.
            action(Action::RestoreSaved, "Restore saved")?,
        ];
        panel.add_child_view(Some(&mut View::from(&actions)));
        Some(Rc::new(Draft {
            panel,
            field,
            status,
            actions,
            buttons,
            id,
            receipt,
            revision: Cell::new(0),
            pending: Cell::new(false),
        }))
    }

    fn status(&self, caption: &str) -> Option<LabelButton> {
        let mut delegate = Status::new();
        let name = CefString::from(caption);
        let label = label_button_create(Some(&mut delegate), Some(&name))?;
        label.set_accessible_name(Some(&name));
        label.set_horizontal_alignment(HorizontalAlignment::LEFT);
        label.set_focusable(0);
        label.set_enabled(0);
        self.appearance.apply_tab(&label, false);
        let light = ((self.menu.background_color() >> 16) & 0xff) >= 128;
        label.set_text_color(
            ButtonState::DISABLED,
            if light { 0xff252138 } else { 0xfff3effe },
        );
        Some(label)
    }

    fn reset(&self, window: &Window) {
        let Some(old) = self.draft.borrow_mut().take() else {
            return;
        };
        if old.panel.is_valid() == 0 {
            return;
        }
        old.panel.set_visible(0);
        if old.field.is_valid() != 0 {
            old.field.set_text(Some(&CefString::from("")));
            old.field.clear_edit_history();
        }
        if self.menu.is_valid() != 0
            && self
                .menu
                .window()
                .is_some_and(|actual| same(&View::from(&actual), &View::from(window)))
            && child(&View::from(&old.panel), &View::from(&self.menu))
        {
            self.menu
                .remove_child_view(Some(&mut View::from(&old.panel)));
        }
    }

    fn finish(
        &self,
        window: &Window,
        source: &View,
        id: &Rc<()>,
        action: Action,
        revision: u64,
        candidate: Option<url::Url>,
    ) {
        let Some(draft) = self.action_draft(window, source, id, action) else {
            return;
        };
        if draft.revision.get() != revision || !draft.pending.replace(false) {
            return;
        }
        if matches!(action, Action::RestoreSaved) {
            let Some(saved) = self.saved_address(window, draft.receipt) else {
                return;
            };
            let Some(next) = revision.checked_add(1) else {
                return;
            };
            if draft.revision.get() != revision
                || draft.pending.get()
                || self
                    .action_draft(window, source, id, action)
                    .is_none_or(|current| !Rc::ptr_eq(&current, &draft))
            {
                return;
            }

            // Restore only this still-owned editor. Invalidate every earlier
            // candidate; a held activation returns to the existing editor
            // which consumes Enter rather than applying or starting Home.
            draft.revision.set(next);
            let text = CefString::from(saved.as_ref().map_or("", url::Url::as_str));
            draft.field.set_text(Some(&text));
            if self
                .current_draft(window)
                .is_none_or(|current| !Rc::ptr_eq(&current, &draft))
            {
                return;
            }
            draft.field.clear_edit_history();
            let caption = CefString::from(if saved.is_some() {
                "Restored saved Home · This window only"
            } else {
                "Restored offline Start · This window only"
            });
            draft.status.set_text(Some(&caption));
            draft.status.set_accessible_name(Some(&caption));
            draft.field.request_focus();
            return;
        }
        if matches!(action, Action::Apply) && candidate.is_none() {
            // Do not echo any part of a refused destination.
            let error = CefString::from(
                "Enter a full HTTP(S) address without credentials. This window only.",
            );
            draft.status.set_text(Some(&error));
            draft.status.set_accessible_name(Some(&error));
            draft.field.request_focus();
            return;
        }
        if !matches!(action, Action::Cancel)
            && !self
                .tabs
                .upgrade()
                .is_some_and(|tabs| tabs.set_session_home(window, draft.receipt, candidate))
        {
            return;
        }
        if let Some(trigger) = self.trigger.get()
            && trigger.is_drawn() != 0
            && trigger.is_enabled() != 0
        {
            trigger.request_focus();
        }
        if self.action_draft(window, source, id, action).is_some() {
            self.reset(window);
            window.layout();
        }
    }
}

fn read_address(field: &Textfield) -> Option<url::Url> {
    if field.is_valid() == 0 || field.is_drawn() == 0 || field.is_enabled() == 0 {
        return None;
    }
    let raw = field.text();
    let units: Option<&sys::_cef_string_utf16_t> = (&raw).into();
    if units.is_some_and(|units| units.length > MAX_HOME_ADDRESS_BYTES) {
        return None;
    }
    let raw = CefString::from(&raw).to_string();
    home_web_url(&raw)
}

wrap_button_delegate! {
    struct Trigger {
        driver: Weak<Driver>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let Some((driver, button)) = self.driver.upgrade().zip(button)
                && let Some(window) = button.window()
            {
                driver.show(&window, button);
            }
        }
    }
}

wrap_button_delegate! {
    struct Status {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 550, height: 24 }
        }
    }

    impl ButtonDelegate {}
}

wrap_textfield_delegate! {
    struct Editor {
        driver: Weak<Driver>,
        id: Rc<()>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 360, height: 28 }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            let Some((driver, field)) = self.driver.upgrade().zip(field) else { return };
            let Some(window) = field.window() else { return };
            if let Some(draft) = driver.current_draft(&window)
                && Rc::ptr_eq(&self.id, &draft.id)
                && field.has_focus() != 0
                && same(&View::from(&*field), &View::from(&draft.field))
            {
                draft.revision.set(draft.revision.get().saturating_add(1));
                draft.pending.set(false);
            }
        }

        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let Some((field, event)) = field.zip(event) else { return 0 };
            if event.windows_key_code != KEY_ENTER || field.has_focus() == 0 {
                return 0; // Menu's existing Escape owns dismiss; Apply is a button.
            }
            let Some((driver, window)) = self.driver.upgrade().zip(field.window()) else { return 0 };
            i32::from(driver.current_draft(&window).is_some_and(|draft| {
                Rc::ptr_eq(&self.id, &draft.id) && same(&View::from(&*field), &View::from(&draft.field))
            }))
        }
    }
}

wrap_button_delegate! {
    struct DraftButton {
        driver: Weak<Driver>,
        id: Rc<()>,
        action: Action,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            let width = if matches!(self.action, Action::RestoreSaved) {
                112
            } else {
                104
            };
            Size { width, height: 26 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some((driver, button)) = self.driver.upgrade().zip(button) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            let Some(draft) = driver.action_draft(&window, &source, &self.id, self.action) else {
                return;
            };
            let revision = draft.revision.get();
            if revision == u64::MAX || draft.pending.get() {
                return;
            }
            let candidate = if matches!(self.action, Action::Apply) {
                read_address(&draft.field)
            } else {
                None
            };
            if driver.action_draft(&window, &source, &self.id, self.action).is_none()
                || draft.revision.get() != revision || draft.pending.replace(true)
            {
                return;
            }
            // Retire the fresh draft, not a view still in CEF's button callback.
            let mut task = Finish::new(
                Rc::downgrade(&driver), window, source, Rc::clone(&self.id), self.action,
                revision, candidate,
            );
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                draft.pending.set(false);
            }
        }
    }
}

wrap_task! {
    struct Finish {
        driver: Weak<Driver>,
        window: Window,
        source: View,
        id: Rc<()>,
        action: Action,
        revision: u64,
        candidate: Option<url::Url>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(driver) = self.driver.upgrade() {
                driver.finish(
                    &self.window, &self.source, &self.id, self.action, self.revision,
                    self.candidate.clone(),
                );
            }
        }
    }
}
