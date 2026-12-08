//! A single live, window-local Work tabs view inside the normal tab picker.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU64,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{
    TabId,
    work_tab_set::{LiveTabs, WorkTabs, WorkTabsView},
};

use super::super::{appearance::ChromeAppearance, tabs::Tabs};
#[path = "work_tab_name.rs"]
mod work_tab_name;
use work_tab_name::NameRow;

pub(in crate::linux) const MIN_WIDTH: i32 = 456;
const CONTROL_HEIGHT: i32 = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::linux) struct Context {
    pub owner: NonZeroU64,
    pub active: TabId,
    pub document_generation: u64,
    pub mounted: Vec<(TabId, i32)>,
}

impl Context {
    fn ids(&self) -> Vec<TabId> {
        self.mounted.iter().map(|(id, _)| *id).collect()
    }

    fn live<'a>(&self, serial: NonZeroU64, ids: &'a [TabId]) -> Option<LiveTabs<'a>> {
        LiveTabs::new(self.owner, serial, self.active, ids)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open,
    Back,
    Mark(bool),
    Select(TabId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Intent {
    serial: NonZeroU64,
    action: Action,
}

struct Command {
    button: LabelButton,
    intent: Intent,
}

struct Trigger {
    command: Command,
    source: Context,
}

struct Presentation {
    serial: NonZeroU64,
    source: Context,
    snapshot: WorkTabsView,
    panel: Panel,
    commands: Vec<Command>,
    name: Rc<NameRow>,
}

#[derive(Clone, Copy)]
pub(in crate::linux) enum Outcome {
    NoChange,
    Refresh { focus_stock_search: bool },
    Activate(TabId),
}

struct NativeMutation<'a>(&'a Cell<bool>);

impl Drop for NativeMutation<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

pub(in crate::linux) struct WorkPicker {
    tabs: Weak<Tabs>,
    host: Panel,
    header: Panel,
    insert_before: LabelButton,
    serial: Cell<u64>,
    projecting: Cell<bool>,
    invalidated: Cell<bool>,
    trigger: RefCell<Option<Trigger>>,
    open: RefCell<Option<Presentation>>,
    retired_trigger: RefCell<Option<LabelButton>>,
    retired_panel: RefCell<Option<Panel>>,
    model: RefCell<Option<(NonZeroU64, WorkTabs)>>,
    pending: RefCell<Option<Rc<()>>>,
    caption: RefCell<Option<String>>,
}

impl WorkPicker {
    pub fn new(
        tabs: Weak<Tabs>,
        host: &Panel,
        header: &Panel,
        insert_before: &LabelButton,
    ) -> Self {
        Self {
            tabs,
            host: host.clone(),
            header: header.clone(),
            insert_before: insert_before.clone(),
            serial: Cell::new(0),
            projecting: Cell::new(false),
            invalidated: Cell::new(false),
            trigger: RefCell::new(None),
            open: RefCell::new(None),
            retired_trigger: RefCell::new(None),
            retired_panel: RefCell::new(None),
            model: RefCell::new(None),
            pending: RefCell::new(None),
            caption: RefCell::new(None),
        }
    }

    fn next(&self) -> Option<NonZeroU64> {
        let next = NonZeroU64::new(self.serial.get().checked_add(1)?)?;
        self.serial.set(next.get());
        Some(next)
    }

    fn begin_mutation(&self) -> Option<NativeMutation<'_>> {
        if self.projecting.replace(true) {
            return None;
        }
        self.invalidated.set(false);
        Some(NativeMutation(&self.projecting))
    }

    pub fn shown(&self) -> bool {
        self.open.borrow().is_some()
    }

    pub fn sync(&self, context: Option<&Context>, appearance: ChromeAppearance) {
        let Some(_changing) = self.begin_mutation() else {
            return;
        };
        // Native actions only post work. A previous control is never rebound
        // to a new TabId or presentation, including while a press is held.
        if self
            .open
            .borrow()
            .as_ref()
            .is_some_and(|item| Some(&item.source) != context)
        {
            self.retire_presentation();
        }
        let visible = self.open.borrow().as_ref().map(|item| {
            (
                item.panel.clone(),
                item.name.clone(),
                item.commands
                    .iter()
                    .map(|row| row.button.clone())
                    .collect::<Vec<_>>(),
            )
        });
        if let Some((panel, name, commands)) = visible {
            appearance.apply_tab_strip(&panel);
            let caption = self.caption.borrow().clone();
            name.sync(
                self.host.window().as_ref(),
                &panel,
                appearance,
                caption.as_deref(),
            );
            for command in &commands {
                appearance.apply_tab(command, false);
            }
            if self.invalidated.get() {
                self.retire_presentation();
            }
            return;
        }

        if self
            .trigger
            .borrow()
            .as_ref()
            .is_some_and(|item| Some(&item.source) != context)
        {
            self.retire_trigger();
        }
        let Some(context) = context else { return };
        let trigger = self
            .trigger
            .borrow()
            .as_ref()
            .map(|item| item.command.button.clone());
        if let Some(trigger) = trigger {
            appearance.apply_tab(&trigger, false);
            if self.invalidated.get() {
                self.retire_trigger();
            }
            return;
        }
        let Some(serial) = self.next() else { return };
        let Some(command) = self.command(serial, Action::Open, "Work tabs", 120) else {
            return;
        };
        let previous = self.retired_trigger.borrow_mut().take();
        if let Some(button) = previous {
            self.header
                .remove_child_view(Some(&mut View::from(&button)));
        }
        // Consume space from Search's flex slot. Keep both existing
        // fixed-width buttons (+ and Recently closed) at the same right edge.
        let anchor = View::from(&self.insert_before);
        let Some(index) = (0..self.header.child_view_count())
            .filter_map(|index| i32::try_from(index).ok())
            .find(|&index| {
                self.header
                    .child_view_at(index)
                    .is_some_and(|child| same(&child, &anchor))
            })
        else {
            return;
        };
        appearance.apply_tab(&command.button, false);
        self.header
            .add_child_view_at(Some(&mut View::from(&command.button)), index);
        self.trigger.replace(Some(Trigger {
            command,
            source: context.clone(),
        }));
        if self.invalidated.get() {
            self.retire_trigger();
        }
    }

    fn retire_trigger(&self) {
        let old = self.trigger.borrow_mut().take();
        if let Some(old) = old {
            self.pending.borrow_mut().take();
            old.command.button.set_enabled(0);
            old.command.button.set_visible(0);
            self.retired_trigger.replace(Some(old.command.button));
        }
    }

    fn retire_presentation(&self) -> bool {
        let old = self.open.borrow_mut().take();
        let Some(old) = old else { return false };
        self.pending.borrow_mut().take();
        old.name.retire();
        for command in &old.commands {
            command.button.set_enabled(0);
        }
        old.panel.set_visible(0);
        self.retired_panel.replace(Some(old.panel));
        true
    }

    pub fn revoke(&self) -> bool {
        // Even if a native layout callback reenters this path, invalidate
        // queued input before allowing a newer presentation to dispatch.
        self.pending.borrow_mut().take();
        let Some(_changing) = self.begin_mutation() else {
            self.invalidated.set(true);
            return false;
        };
        self.retire_trigger();
        self.retire_presentation()
    }

    pub fn forget_closed(&self, id: TabId) {
        self.revoke();
        if let Some((owner, model)) = self.model.borrow_mut().as_mut() {
            model.forget_closed(*owner, id);
        }
    }

    pub fn focus_back(&self) {
        let back = self.open.borrow().as_ref().and_then(|item| {
            item.commands
                .iter()
                .find(|button| button.intent.action == Action::Back)
                .map(|button| button.button.clone())
        });
        if let Some(back) = back.filter(|button| button.is_drawn() != 0) {
            back.request_focus();
        }
    }

    fn command(
        &self,
        serial: NonZeroU64,
        action: Action,
        caption: &str,
        width: i32,
    ) -> Option<Command> {
        let intent = Intent { serial, action };
        let mut delegate = WorkCommand::new(self.tabs.clone(), intent, width);
        let text = CefString::from(caption);
        let button = label_button_create(Some(&mut delegate), Some(&text))?;
        button.set_accessible_name(Some(&text));
        button.set_focusable(1);
        Some(Command { button, intent })
    }

    fn mount(
        &self,
        window: &Window,
        context: &Context,
        labels: &[(TabId, String)],
        appearance: ChromeAppearance,
    ) -> Option<()> {
        let _changing = self.begin_mutation()?;
        let serial = self.next()?;
        let ids = context.ids();
        let live = context.live(serial, &ids)?;
        let snapshot = {
            let mut owner_model = self.model.borrow_mut();
            let (owner, model) =
                owner_model.get_or_insert_with(|| (context.owner, WorkTabs::new(context.owner)));
            if *owner != context.owner {
                return None;
            }
            model.observe(live)?
        };
        let panel = panel_create(None)?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 3,
            inside_border_insets: Insets {
                top: 2,
                left: 0,
                bottom: 2,
                right: 0,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        panel.set_visible(0);
        let name = Rc::new(NameRow::new(
            self.tabs.clone(),
            serial,
            snapshot.rows().is_empty(),
        )?);
        let caption = self.caption.borrow().clone();
        name.sync(Some(window), &panel, appearance, caption.as_deref());
        let mut commands = vec![self.command(serial, Action::Back, "Back to open tabs", 120)?];
        let add = !snapshot.active_is_member();
        commands.push(self.command(
            serial,
            Action::Mark(add),
            if add {
                "Add current tab"
            } else {
                "Remove current tab"
            },
            120,
        )?);
        for &id in snapshot.rows() {
            let index = ids.iter().position(|entry| *entry == id)?;
            let title = &labels.iter().find(|(entry, _)| *entry == id)?.1;
            commands.push(self.command(
                serial,
                Action::Select(id),
                &row_caption(index + 1, title),
                240,
            )?);
        }
        appearance.apply_tab_strip(&panel);
        name.attach(&panel);
        for control in &commands {
            appearance.apply_tab(&control.button, false);
            panel.add_child_view(Some(&mut View::from(&control.button)));
        }
        let previous = self.retired_panel.borrow_mut().take();
        if let Some(previous) = previous {
            self.host
                .remove_child_view(Some(&mut View::from(&previous)));
        }
        self.retire_trigger();
        self.host.add_child_view(Some(&mut View::from(&panel)));
        self.open.replace(Some(Presentation {
            serial,
            source: context.clone(),
            snapshot,
            panel: panel.clone(),
            commands,
            name,
        }));
        panel.set_visible(1);
        if self.invalidated.get() {
            self.retire_presentation();
            return None;
        }
        Some(())
    }

    fn exact(&self, window: &Window, control: &Button, intent: Intent, context: &Context) -> bool {
        if currently_on(ThreadId::UI) == 0
            || self.projecting.get()
            || (intent.action == Action::Open && self.shown())
            || window.is_active() == 0
            || self.host.is_drawn() == 0
            || control.is_valid() == 0
            || control.is_enabled() == 0
            || control.is_drawn() == 0
            || !control
                .window()
                .is_some_and(|actual| same(&View::from(&actual), &View::from(window)))
        {
            return false;
        }
        let bounds = control.bounds_in_screen();
        let client = window.client_area_bounds_in_screen();
        if bounds.width <= 0
            || bounds.height <= 0
            || bounds.x < client.x
            || bounds.y < client.y
            || bounds.x.saturating_add(bounds.width) > client.x.saturating_add(client.width)
            || bounds.y.saturating_add(bounds.height) > client.y.saturating_add(client.height)
        {
            return false;
        }
        let projected = if intent.action == Action::Open {
            self.trigger
                .borrow()
                .as_ref()
                .filter(|item| &item.source == context && item.command.intent == intent)
                .map(|item| (item.command.button.clone(), self.header.clone()))
        } else {
            self.open
                .borrow()
                .as_ref()
                .filter(|item| &item.source == context && item.serial == intent.serial)
                .and_then(|item| {
                    item.commands
                        .iter()
                        .find(|command| command.intent == intent)
                        .map(|command| (command.button.clone(), item.panel.clone()))
                })
        };
        projected.is_some_and(|(expected, parent)| {
            same(&View::from(&expected), &View::from(control))
                && control
                    .parent_view()
                    .is_some_and(|actual| same(&actual, &View::from(&parent)))
                && parent
                    .parent_view()
                    .is_some_and(|actual| same(&actual, &View::from(&self.host)))
        })
    }

    fn queue(&self, window: &Window, control: &Button, intent: Intent, context: Context) {
        if !self.exact(window, control, intent, &context) || self.pending.borrow().is_some() {
            return;
        }
        let ticket = Rc::new(());
        self.pending.replace(Some(ticket.clone()));
        let mut task = CommitWorkCommand::new(
            self.tabs.clone(),
            window.clone(),
            control.clone(),
            intent,
            context,
            ticket.clone(),
        );
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.take(&ticket);
        }
    }

    fn take(&self, ticket: &Rc<()>) -> bool {
        let mut pending = self.pending.borrow_mut();
        if !pending
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, ticket))
        {
            return false;
        }
        pending.take();
        true
    }

    fn commit(
        &self,
        window: &Window,
        source: &Button,
        intent: Intent,
        current: &Context,
        labels: &[(TabId, String)],
        appearance: ChromeAppearance,
    ) -> Outcome {
        if !self.exact(window, source, intent, current) {
            return Outcome::NoChange;
        }
        if intent.action == Action::Open {
            return if self.mount(window, current, labels, appearance).is_some() {
                Outcome::Refresh {
                    focus_stock_search: false,
                }
            } else {
                Outcome::NoChange
            };
        }
        let result = {
            let open = self.open.borrow();
            let Some(shown) = open.as_ref() else {
                return Outcome::NoChange;
            };
            let ids = current.ids();
            let Some(live) = current.live(intent.serial, &ids) else {
                return Outcome::NoChange;
            };
            let mut owner_model = self.model.borrow_mut();
            let Some((owner, model)) = owner_model.as_mut() else {
                return Outcome::NoChange;
            };
            if *owner != current.owner {
                return Outcome::NoChange;
            }
            match intent.action {
                Action::Open => Outcome::NoChange,
                Action::Back => Outcome::Refresh {
                    focus_stock_search: true,
                },
                Action::Mark(value) => {
                    if model.set_active_member(&shown.snapshot, live, value) {
                        Outcome::Refresh {
                            focus_stock_search: true,
                        }
                    } else {
                        Outcome::NoChange
                    }
                }
                Action::Select(id) => model
                    .chosen_member(&shown.snapshot, live, id)
                    .map_or(Outcome::NoChange, Outcome::Activate),
            }
        };
        if !matches!(result, Outcome::NoChange)
            && let Some(_changing) = self.begin_mutation()
        {
            self.retire_presentation();
        }
        result
    }
}

fn row_caption(index: usize, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() || title.chars().any(|ch| {
        ch.is_control() || matches!(ch, '.' | ':' | '/' | '\\' | '@' | '?' | '#' | '='
            | '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return format!("Tab {index}");
    }
    let title: String = title.chars().take(32).collect();
    format!("Tab {index}: {title}")
}

fn same(a: &View, b: &View) -> bool {
    a.is_valid() != 0 && b.is_valid() != 0 && a.is_same(Some(&mut b.clone())) != 0
}

fn label(caption: &str) -> Option<LabelButton> {
    let mut delegate = WorkLabel::new();
    let text = CefString::from(caption);
    let label = label_button_create(Some(&mut delegate), Some(&text))?;
    label.set_focusable(0);
    label.set_enabled(0);
    label.set_accessible_name(Some(&text));
    Some(label)
}

fn paint_label(appearance: ChromeAppearance, label: &LabelButton) {
    appearance.apply_tab(label, false);
    let canvas = label.background_color();
    let text = if ((canvas >> 16) & 0xff) >= 128 {
        0xff252138
    } else {
        0xfff3effe
    };
    label.set_text_color(ButtonState::DISABLED, text);
}

wrap_button_delegate! {
    struct WorkLabel {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: CONTROL_HEIGHT }
        }
    }
    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct WorkCommand {
        tabs: Weak<Tabs>,
        intent: Intent,
        width: i32,
    }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: CONTROL_HEIGHT }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if currently_on(ThreadId::UI) != 0
                && let Some(window) = button.window()
                && let Some(picker) = tabs.work_picker()
                && let Some(context) = tabs.work_picker_context(&window)
            {
                picker.queue(&window, button, self.intent, context);
            }
        }
    }
}

wrap_task! {
    struct CommitWorkCommand {
        tabs: Weak<Tabs>,
        window: Window,
        source: Button,
        intent: Intent,
        expected: Context,
        ticket: Rc<()>,
    }
    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(tabs) = self.tabs.upgrade() else { return };
            let Some(picker) = tabs.work_picker() else { return };
            if !picker.take(&self.ticket) {
                return;
            }
            let Some(current) = tabs.work_picker_context(&self.window) else { return };
            if current != self.expected {
                return;
            }
            let rows = tabs.work_picker_titles();
            let outcome = picker.commit(
                &self.window, &self.source, self.intent, &current, &rows, tabs.work_picker_appearance(),
            );
            // Hiding retired native controls may itself dispatch UI work.
            // Do not activate a tab after it invalidated our fresh receipt.
            let outcome = if matches!(outcome, Outcome::Activate(_))
                && tabs.work_picker_context(&self.window).as_ref() != Some(&self.expected)
            {
                Outcome::Refresh { focus_stock_search: false }
            } else {
                outcome
            };
            tabs.apply_work_picker_outcome(&self.window, outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::row_caption;

    #[test]
    fn work_row_captions_use_stock_ordinals_without_address_like_titles() {
        assert_eq!(row_caption(3, "Alpha report"), "Tab 3: Alpha report");
        assert_eq!(row_caption(3, "https://example.test/secret"), "Tab 3");
        assert_eq!(row_caption(3, "sample.example"), "Tab 3");
        assert_eq!(row_caption(3, "\u{202e}hidden"), "Tab 3");
        assert_eq!(row_caption(3, &"x".repeat(64)).chars().count(), 39);
    }
}
