//! Window-local view of verified attachment cancellations, not a download manager.
//! No filename, source URL, destination, download controls, or persistent state.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::appearance::ConceptColors;

const PANEL_ID: i32 = 960;
pub(super) const CLOSE_DOWNLOADS: i32 = 961;
const DONE_ID: i32 = 962;
const RESET_COUNT_ID: i32 = 963;
const RESET_COUNT_WIDTH: i32 = 112;
const RESET_MIN_WIDTH: i32 = 120 + RESET_COUNT_WIDTH + 62 + 12 + 24;
const KEY_ESCAPE: i32 = 27;
const DISPLAY_LIMIT: u8 = 100;

#[derive(Clone, Copy)]
struct Activity {
    count: u8,
    revision: Option<u64>,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            count: 0,
            revision: Some(0),
        }
    }
}

impl Activity {
    fn record(&mut self) {
        self.count = self.count.saturating_add(1).min(DISPLAY_LIMIT);
        // A visually identical 100+ count still represents a new receipt.
        self.revision = self.revision.and_then(|revision| revision.checked_add(1));
    }

    fn can_review(self) -> Option<u64> {
        self.revision
            .filter(|revision| self.count != 0 && *revision != u64::MAX)
    }

    fn reset_reviewed(&mut self, reviewed: u64) -> bool {
        if self.can_review() != Some(reviewed) {
            return false;
        }
        self.revision = reviewed.checked_add(1);
        self.count = 0;
        true
    }

    fn summary(self) -> String {
        match self.count {
            0 => "No recorded downloads".to_owned(),
            1 => "1 attachment not saved".to_owned(),
            DISPLAY_LIMIT => "100+ attachments not saved".to_owned(),
            count => format!("{count} attachments not saved"),
        }
    }
}

pub(super) struct DownloadsPanel(Rc<Driver>);

struct Driver {
    ui: OnceCell<Controls>,
    activity: Cell<Activity>,
    reset: RefCell<Option<Rc<ResetMount>>>,
    colors: ConceptColors,
    open: Cell<bool>,
    retired: Cell<bool>,
    restore_focus: Box<dyn Fn(&Window)>,
}

struct Controls {
    panel: Panel,
    header: Panel,
    summary: LabelButton,
    done: LabelButton,
}

struct ResetMount {
    button: LabelButton,
    id: Rc<()>,
    revision: u64,
    pending: Cell<bool>,
}

impl DownloadsPanel {
    pub(super) fn build(
        colors: ConceptColors,
        restore_focus: impl Fn(&Window) + 'static,
    ) -> Option<Self> {
        if currently_on(ThreadId::UI) == 0 {
            return None;
        }
        let driver = Rc::new(Driver {
            ui: OnceCell::new(),
            activity: Cell::new(Activity::default()),
            reset: RefCell::new(None),
            colors,
            open: Cell::new(false),
            retired: Cell::new(false),
            restore_focus: Box::new(restore_focus),
        });
        let mut theme = DownloadsTheme::new(colors);
        let panel = panel_create(Some(&mut theme))?;
        panel.set_id(PANEL_ID);
        panel.set_visible(0);
        panel.set_background_color(colors.toolbar);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            between_child_spacing: 2,
            inside_border_insets: Insets {
                left: 12,
                right: 12,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let header = panel_create(None)?;
        let layout = header.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let weak = Rc::downgrade(&driver);
        let heading = button(&weak, colors, "Downloads", false, 120)?;
        let done = button(&weak, colors, "Done", true, 62)?;
        done.set_id(DONE_ID);
        let mut heading_view = View::from(&heading);
        header.add_child_view(Some(&mut heading_view));
        layout.set_flex_for_view(Some(&mut heading_view), 1);
        header.add_child_view(Some(&mut View::from(&done)));
        panel.add_child_view(Some(&mut View::from(&header)));
        let summary = button(&weak, colors, "", false, 250)?;
        summary.set_enabled_text_colors(colors.text);
        panel.add_child_view(Some(&mut View::from(&summary)));
        let scope = button(&weak, colors, "Activity in this window only", false, 250)?;
        panel.add_child_view(Some(&mut View::from(&scope)));
        driver
            .ui
            .set(Controls {
                panel,
                header,
                summary,
                done,
            })
            .ok()?;
        Some(Self(driver))
    }

    /// The parent is always the actual native window, with this panel placed
    /// in its chrome. Never embed or inject into a browser document.
    pub(super) fn attach_before(&self, window: &Window, deck: &View) -> bool {
        if !usable(window) || self.0.retired.get() {
            return false;
        }
        let Some(ui) = self.0.ui.get() else {
            return false;
        };
        if ui.panel.is_attached() != 0 || window.view_for_id(PANEL_ID).is_some() {
            return false;
        }
        let Some(index) = (0..window.child_view_count())
            .filter_map(|n| i32::try_from(n).ok())
            .find(|&index| {
                window
                    .child_view_at(index)
                    .is_some_and(|child| same(&child, deck))
            })
        else {
            return false;
        };
        let mut panel = View::from(&ui.panel);
        window.add_child_view_at(Some(&mut panel), index);
        let attached = registered(window, ui)
            && window
                .child_view_at(index)
                .is_some_and(|child| same(&child, &panel));
        if !attached && ui.panel.is_attached() != 0 {
            window.remove_child_view(Some(&mut panel));
        }
        attached
    }

    /// Invoke only from the already-validated CEF receipt transition into
    /// observed cancellation. There is no event path from webpage messages.
    pub(super) fn record_not_saved(&self, window: &Window) {
        if self.0.retired.get() || !active(window) {
            return;
        }
        let Some(ui) = self.0.ui.get().filter(|ui| registered(window, ui)) else {
            return;
        };
        let mut activity = self.0.activity.get();
        activity.record();
        self.0.activity.set(activity);
        if self.0.open.get() {
            set_label(&ui.summary, &activity.summary());
            let reset = self.0.reset.borrow().clone();
            if let Some(reset) = reset {
                // Do not silently rebind an armed control to the new count.
                // A fresh opening presents a new action for the new receipt.
                reset.button.set_enabled(0);
            }
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Invoke only from the exact native Downloads toolbar action.
    pub(super) fn open(&self, window: &Window) -> bool {
        if self.0.retired.get() || self.0.open.get() || !active(window) {
            return false;
        }
        let Some(ui) = self.0.ui.get().filter(|ui| registered(window, ui)) else {
            return false;
        };
        self.0.open.set(true);
        set_label(&ui.summary, &self.0.activity.get().summary());
        self.0.mount_reset(window, ui);
        ui.panel.set_visible(1);
        window.set_accelerator(CLOSE_DOWNLOADS, KEY_ESCAPE, 0, 0, 0, 1);
        window.layout();
        if !active(window) || ui.done.is_drawn() == 0 {
            self.0.dismiss(false);
            return false;
        }
        ui.done.request_focus();
        if !self.0.open.get() || ui.done.has_focus() == 0 {
            self.0.dismiss(false);
            return false;
        }
        true
    }

    pub(super) fn dismiss(&self, restore_focus: bool) -> bool {
        self.0.dismiss(restore_focus)
    }

    pub(super) fn retire(&self) {
        self.0.retired.set(true);
        self.0.open.set(false);
        self.0.activity.set(Activity::default());
        let _ = self.0.reset.borrow_mut().take();
    }
}

impl Driver {
    fn mount_reset(self: &Rc<Self>, window: &Window, ui: &Controls) {
        let Some(revision) = self.activity.get().can_review() else {
            return;
        };
        if window.client_area_bounds_in_screen().width < RESET_MIN_WIDTH
            || self.reset.borrow().is_some()
            || ui.header.child_view_count() != 2
        {
            return;
        }
        let id = Rc::new(());
        let mut delegate = ResetCountButton::new(Rc::downgrade(self), Rc::clone(&id), self.colors);
        let label = CefString::from("Reset count");
        let Some(button) = label_button_create(Some(&mut delegate), Some(&label)) else {
            return;
        };
        let accessible = CefString::from("Reset displayed activity count for this window");
        button.set_id(RESET_COUNT_ID);
        button.set_accessible_name(Some(&accessible));
        button.set_tooltip_text(Some(&accessible));
        button.set_focusable(1);
        button.set_enabled_text_colors(self.colors.text);
        let reset = Rc::new(ResetMount {
            button,
            id,
            revision,
            pending: Cell::new(false),
        });
        self.reset.replace(Some(Rc::clone(&reset)));
        ui.header
            .add_child_view_at(Some(&mut View::from(&reset.button)), 1);
    }

    fn unmount_reset(&self, ui: &Controls) {
        let reset = self.reset.borrow_mut().take();
        if let Some(reset) = reset
            && reset.button.is_valid() != 0
            && reset
                .button
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(&ui.header)))
        {
            ui.header
                .remove_child_view(Some(&mut View::from(&reset.button)));
        }
    }

    fn reset_source(&self, id: &Rc<()>) -> Option<(&Controls, Window, Rc<ResetMount>)> {
        if currently_on(ThreadId::UI) == 0 || !self.open.get() || self.retired.get() {
            return None;
        }
        let ui = self.ui.get()?;
        let window = ui.panel.window()?;
        let reset = self.reset.try_borrow().ok()?.clone()?;
        (Rc::ptr_eq(&reset.id, id)
            && self.activity.get().can_review() == Some(reset.revision)
            && active(&window)
            && registered(&window, ui)
            && window.client_area_bounds_in_screen().width >= RESET_MIN_WIDTH
            && ui.panel.is_drawn() != 0
            && ui
                .header
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(&ui.panel)))
            && reset.button.id() == RESET_COUNT_ID
            && reset.button.is_drawn() != 0
            && reset.button.is_enabled() != 0
            && reset.button.bounds().width >= RESET_COUNT_WIDTH
            && window
                .view_for_id(RESET_COUNT_ID)
                .is_some_and(|view| same(&view, &View::from(&reset.button)))
            && reset
                .button
                .parent_view()
                .is_some_and(|parent| same(&parent, &View::from(&ui.header))))
        .then_some((ui, window, reset))
    }

    fn finish_reset(&self, id: &Rc<()>) {
        let Some((ui, window, reset)) = self.reset_source(id) else {
            return;
        };
        if !reset.pending.replace(false) {
            return;
        }

        // Hold subsequent keyboard events in a harmless status control,
        // never move from the retired Reset button directly to Done.
        ui.summary.set_enabled(1);
        ui.summary.set_focusable(1);
        ui.summary.request_focus();
        if ui.summary.has_focus() == 0 {
            ui.summary.set_focusable(0);
            ui.summary.set_enabled(0);
            return;
        }
        if self.reset_source(id).is_none() {
            return;
        }
        let mut activity = self.activity.get();
        if activity.reset_reviewed(reset.revision) {
            self.activity.set(activity);
            set_label(&ui.summary, &activity.summary());
            self.unmount_reset(ui);
            window.layout();
        }
    }

    fn dismiss(&self, restore_focus: bool) -> bool {
        if currently_on(ThreadId::UI) == 0 || !self.open.replace(false) {
            return false;
        }
        let Some(ui) = self.ui.get() else {
            return true;
        };
        let Some(window) = ui.panel.window().filter(|win| registered(win, ui)) else {
            return true;
        };
        window.remove_accelerator(CLOSE_DOWNLOADS);
        ui.panel.set_visible(0);
        self.unmount_reset(ui);
        ui.summary.set_focusable(0);
        ui.summary.set_enabled(0);
        set_label(&ui.summary, "");
        window.layout();
        if restore_focus && active(&window) {
            (self.restore_focus)(&window);
        }
        true
    }

    fn done_pressed(&self, button: &Button) {
        if currently_on(ThreadId::UI) == 0 || !self.open.get() || self.retired.get() {
            return;
        }
        let Some(ui) = self.ui.get() else {
            return;
        };
        if let Some(window) = ui.panel.window()
            && active(&window)
            && registered(&window, ui)
            && same(&View::from(button), &View::from(&ui.done))
            && button.is_drawn() != 0
            && button.is_enabled() != 0
            && button.has_focus() != 0
        {
            self.dismiss(true);
        }
    }
}

fn usable(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0 && window.is_valid() != 0 && window.is_closed() == 0
}

fn active(window: &Window) -> bool {
    usable(window) && window.is_active() != 0
}

fn same(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn registered(window: &Window, ui: &Controls) -> bool {
    usable(window)
        && ui.panel.is_valid() != 0
        && ui.panel.is_attached() != 0
        && ui
            .panel
            .parent_view()
            .is_some_and(|parent| same(&parent, &View::from(window)))
        && window
            .view_for_id(PANEL_ID)
            .is_some_and(|view| same(&view, &View::from(&ui.panel)))
}

fn set_label(label: &LabelButton, value: &str) {
    let text = CefString::from(value);
    label.set_text(Some(&text));
    label.set_accessible_name(Some(&text));
}

fn button(
    driver: &Weak<Driver>,
    colors: ConceptColors,
    title: &str,
    interactive: bool,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = DownloadsButton::new(driver.clone(), colors, interactive, width);
    let text = CefString::from(title);
    let button = label_button_create(Some(&mut delegate), Some(&text))?;
    button.set_accessible_name(Some(&text));
    button.set_focusable(i32::from(interactive));
    button.set_enabled(i32::from(interactive));
    if !interactive {
        button.set_horizontal_alignment(HorizontalAlignment::LEFT);
        button.set_text_color(ButtonState::DISABLED, colors.text);
    } else {
        button.set_enabled_text_colors(colors.text);
    }
    Some(button)
}

wrap_panel_delegate! {
    struct DownloadsTheme {
        colors: ConceptColors,
    }
    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(self.colors.toolbar);
            }
        }
    }
    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct DownloadsButton {
        driver: Weak<Driver>,
        colors: ConceptColors,
        interactive: bool,
        width: i32,
    }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: 24 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 0, height: 24 }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view
                && let Some(label) = view.as_button().and_then(|button| button.as_label_button())
            {
                if self.interactive {
                    label.set_enabled_text_colors(self.colors.text);
                } else {
                    label.set_text_color(ButtonState::DISABLED, self.colors.text);
                }
            }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if self.interactive
                && let (Some(driver), Some(button)) = (self.driver.upgrade(), button)
            {
                driver.done_pressed(button);
            }
        }
    }
}

wrap_button_delegate! {
    struct ResetCountButton {
        driver: Weak<Driver>,
        id: Rc<()>,
        colors: ConceptColors,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: RESET_COUNT_WIDTH, height: 24 }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view
                && let Some(label) = view.as_button().and_then(|button| button.as_label_button())
            {
                label.set_enabled_text_colors(self.colors.text);
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some((driver, button)) = self.driver.upgrade().zip(button) else { return };
            let Some((_, _, reset)) = driver.reset_source(&self.id) else { return };
            if !same(&View::from(&*button), &View::from(&reset.button))
                || button.has_focus() == 0
                || reset.pending.replace(true)
            {
                return;
            }
            // Retire the native source only outside its CEF input callback.
            let mut task = FinishResetCount::new(Rc::downgrade(&driver), Rc::clone(&self.id));
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                reset.pending.set(false);
            }
        }
    }
}

wrap_task! {
    struct FinishResetCount {
        driver: Weak<Driver>,
        id: Rc<()>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(driver) = self.driver.upgrade() {
                driver.finish_reset(&self.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_start_empty_and_confirmed_receipts_do_not_cross_windows() {
        let mut first = Activity::default();
        let second = Activity::default();
        assert_eq!(first.summary(), "No recorded downloads");
        first.record();
        assert_eq!(first.summary(), "1 attachment not saved");
        first.record();
        assert_eq!(first.summary(), "2 attachments not saved");
        assert_eq!(second.summary(), "No recorded downloads");
    }

    #[test]
    fn exact_reset_is_single_use_and_does_not_hide_later_or_saturated_receipts() {
        let mut activity = Activity::default();
        assert!(activity.can_review().is_none());
        activity.record();
        let first = activity.can_review().unwrap();
        assert!(activity.reset_reviewed(first));
        assert!(!activity.reset_reviewed(first));
        assert_eq!(activity.summary(), "No recorded downloads");
        activity.record();
        assert!(!activity.reset_reviewed(first));
        assert_eq!(activity.summary(), "1 attachment not saved");

        for _ in 0..DISPLAY_LIMIT {
            activity.record();
        }
        let saturated = activity.can_review().unwrap();
        activity.record();
        assert_eq!(activity.summary(), "100+ attachments not saved");
        assert!(!activity.reset_reviewed(saturated));
        assert!(activity.reset_reviewed(activity.can_review().unwrap()));
        assert_eq!(activity.summary(), "No recorded downloads");

        activity.revision = Some(u64::MAX);
        activity.record();
        assert!(activity.can_review().is_none());
        assert_eq!(activity.summary(), "1 attachment not saved");
    }

    #[test]
    fn activity_is_bounded_and_never_suggests_a_file_was_saved() {
        let mut activity = Activity::default();
        for _ in 0..99 {
            activity.record();
        }
        assert_eq!(activity.summary(), "99 attachments not saved");
        for _ in 0..500 {
            activity.record();
        }
        assert_eq!(activity.summary(), "100+ attachments not saved");
    }
}
