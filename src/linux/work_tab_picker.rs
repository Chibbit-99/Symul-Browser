//! A single live, window-local Work tabs view inside the normal tab picker.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU64,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{
    TabId,
    work_tab_set::{LiveTabs, WorkSetMove, WorkSetSlot, WorkSets, WorkSetsView},
};

use super::super::{appearance::ChromeAppearance, tabs::Tabs};
#[path = "work_tab_name.rs"]
mod work_tab_name;
use work_tab_name::NameRow;

pub(in crate::linux) const MIN_WIDTH: i32 = 456;
const CONTROL_HEIGHT: i32 = 30;
const GROUP_MIN_WIDTH: i32 = 900;
const MOVE_MIN_WIDTH: i32 = 1000;
const MOVE_WIDTH: i32 = 160;

fn group_fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= GROUP_MIN_WIDTH
}

fn move_fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= MOVE_MIN_WIDTH
}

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
    CreateSecond,
    Switch(WorkSetSlot),
    ReviewMerge,
    ConfirmMerge,
    ReviewMove,
    ConfirmMove,
}

impl Action {
    fn is_group(self) -> bool {
        matches!(
            self,
            Self::CreateSecond
                | Self::Switch(_)
                | Self::ReviewMerge
                | Self::ConfirmMerge
                | Self::ReviewMove
                | Self::ConfirmMove
        )
    }

    fn is_move(self) -> bool {
        matches!(self, Self::ReviewMove | Self::ConfirmMove)
    }
}

enum Review {
    None,
    Merge,
    Move(WorkSetMove),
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
    snapshot: WorkSetsView,
    review: Review,
    move_eligible: bool,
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
    model: RefCell<Option<WorkSets>>,
    owner: Cell<Option<NonZeroU64>>,
    pending: RefCell<Option<Rc<()>>>,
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
            owner: Cell::new(None),
            pending: RefCell::new(None),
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
        if self.open.borrow().as_ref().is_some_and(|item| {
            Some(&item.source) != context
                || item.commands.iter().any(|row| row.intent.action.is_group())
                    != self.host.window().as_ref().is_some_and(group_fits)
                || item.commands.iter().any(|row| row.intent.action.is_move())
                    != (item.move_eligible && self.host.window().as_ref().is_some_and(move_fits))
        }) {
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
            let caption = self.caption();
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
        if let Some(model) = self.model.borrow_mut().as_mut()
            && let Some(owner) = self.owner.get()
        {
            model.forget_closed(owner, id);
        }
    }

    fn caption(&self) -> Option<String> {
        let model = self.model.try_borrow().ok()?;
        let model = model.as_ref()?;
        model
            .current_label()
            .or_else(|| model.current_name())
            .map(str::to_owned)
    }

    fn name(&self) -> Option<String> {
        self.model
            .try_borrow()
            .ok()?
            .as_ref()?
            .current_name()
            .map(str::to_owned)
    }

    fn can_name(&self, context: &Context, serial: NonZeroU64, name: Option<&str>) -> bool {
        let can = || -> Option<bool> {
            let ids = context.ids();
            let live = context.live(serial, &ids)?;
            let open = self.open.try_borrow().ok()?;
            let shown = open.as_ref()?;
            let models = self.model.try_borrow().ok()?;
            let model = models.as_ref()?;
            Some(
                shown.serial == serial
                    && shown.source == *context
                    && model.can_rename(&shown.snapshot, live, name),
            )
        };
        can() == Some(true)
    }

    fn save_name(&self, context: &Context, serial: NonZeroU64, name: Option<String>) -> Option<()> {
        let ids = context.ids();
        let live = context.live(serial, &ids)?;
        let mut open = self.open.try_borrow_mut().ok()?;
        let shown = open.as_mut()?;
        if shown.serial != serial || shown.source != *context {
            return None;
        }
        let mut model = self.model.try_borrow_mut().ok()?;
        let model = model.as_mut()?;
        if !model.rename(&shown.snapshot, live, name) {
            return None;
        }
        // Naming does not retarget any control. Refresh the model receipt
        // for already mounted membership actions in the same group.
        shown.snapshot = model.observe(live)?;
        Some(())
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
        review: Review,
    ) -> Option<()> {
        let _changing = self.begin_mutation()?;
        let serial = self.next()?;
        let ids = context.ids();
        let live = context.live(serial, &ids)?;
        let (snapshot, action, can_merge, move_plan) = {
            let mut shared = self.model.borrow_mut();
            let model = shared.get_or_insert_with(|| {
                self.owner.set(Some(context.owner));
                WorkSets::new(context.owner)
            });
            let action = group_fits(window).then(|| {
                model.other().map_or_else(
                    || (Action::CreateSecond, "Create second set".to_owned()),
                    |(slot, name)| (Action::Switch(slot), format!("Switch to {name}")),
                )
            });
            let snapshot = model.observe(live)?;
            let can_merge = action.is_some() && model.can_merge_second(&snapshot, live);
            let move_plan = if matches!(review, Review::Merge) {
                None
            } else {
                model.move_plan(&snapshot, live)
            };
            (snapshot, action, can_merge, move_plan)
        };
        let review_heading = match &review {
            Review::None => None,
            Review::Merge if can_merge => Some("Remove second grouping and name?".to_owned()),
            Review::Move(plan) if move_fits(window) && move_plan.as_ref() == Some(plan) => {
                Some(format!("Move tab to {}?", plan.destination_label()))
            }
            _ => return None,
        };
        let move_eligible = move_plan.is_some();
        let move_control = if let Some(plan) = move_plan.filter(|_| move_fits(window)) {
            let (action, label) = if matches!(review, Review::Move(_)) {
                (Action::ConfirmMove, "Confirm move")
            } else {
                (Action::ReviewMove, "Move current tab")
            };
            let control = self.command(serial, action, label, MOVE_WIDTH)?;
            let hint = CefString::from(
                format!(
                    "{label} to {}. Keep the tab open.",
                    plan.destination_label()
                )
                .as_str(),
            );
            control.button.set_accessible_name(Some(&hint));
            control.button.set_tooltip_text(Some(&hint));
            Some(control)
        } else {
            None
        };
        let group = if let Some((action, label)) = action {
            Some(self.command(serial, action, &label, 218)?)
        } else {
            None
        };
        // The new move review needs room for the complete destination label.
        // Temporarily omit only Merge; the stock Switch/Name anchors stay fixed.
        let merge = if can_merge && !matches!(review, Review::Move(_)) {
            let (action, label) = if matches!(review, Review::Merge) {
                (Action::ConfirmMerge, "Keep tabs open and merge")
            } else {
                (Action::ReviewMerge, "Merge into first")
            };
            let control = self.command(serial, action, label, 192)?;
            control.button.set_tooltip_text(Some(&CefString::from(
                "Keep tabs open; remove the second Work set grouping and name",
            )));
            Some(control)
        } else {
            None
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
            group.as_ref().map(|action| action.button.clone()),
            merge.as_ref().map(|action| action.button.clone()),
            move_control.as_ref().map(|action| action.button.clone()),
            review_heading,
        )?);
        let caption = self.caption();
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
        commands.extend(group.into_iter().chain(merge).chain(move_control));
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
            review,
            move_eligible,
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
            || (intent.action.is_group() && !group_fits(window))
            || (intent.action.is_move() && !move_fits(window))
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
                .map(|item| (item.command.button.clone(), self.header.clone(), None))
        } else {
            self.open
                .borrow()
                .as_ref()
                .filter(|item| &item.source == context && item.serial == intent.serial)
                .and_then(|item| {
                    item.commands
                        .iter()
                        .find(|command| command.intent == intent)
                        .map(|command| {
                            let host = item.panel.clone();
                            if command.intent.action.is_group() {
                                (command.button.clone(), item.name.group_parent(), Some(host))
                            } else {
                                (command.button.clone(), host, None)
                            }
                        })
                })
        };
        projected.is_some_and(|(expected, parent, outer)| {
            let ancestor = outer.as_ref().unwrap_or(&parent);
            same(&View::from(&expected), &View::from(control))
                && control
                    .parent_view()
                    .is_some_and(|actual| same(&actual, &View::from(&parent)))
                && outer.as_ref().is_none_or(|outer| {
                    parent
                        .parent_view()
                        .is_some_and(|actual| same(&actual, &View::from(outer)))
                })
                && ancestor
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
            return if self
                .mount(window, current, labels, appearance, Review::None)
                .is_some()
            {
                Outcome::Refresh {
                    focus_stock_search: false,
                }
            } else {
                Outcome::NoChange
            };
        }
        if intent.action.is_group() {
            let mut review = if intent.action == Action::ReviewMerge {
                Review::Merge
            } else {
                Review::None
            };
            let changed = {
                let open = self.open.borrow();
                let Some(shown) = open.as_ref() else {
                    return Outcome::NoChange;
                };
                let ids = current.ids();
                let Some(live) = current.live(intent.serial, &ids) else {
                    return Outcome::NoChange;
                };
                let mut models = self.model.borrow_mut();
                let Some(model) = models.as_mut() else {
                    return Outcome::NoChange;
                };
                match intent.action {
                    Action::CreateSecond => model.create_second(&shown.snapshot, live),
                    Action::Switch(target) => model.switch(&shown.snapshot, live, target),
                    Action::ReviewMerge => model.can_merge_second(&shown.snapshot, live),
                    Action::ConfirmMerge => model.merge_second(&shown.snapshot, live),
                    Action::ReviewMove => {
                        if let Some(plan) = model.move_plan(&shown.snapshot, live) {
                            review = Review::Move(plan);
                            true
                        } else {
                            false
                        }
                    }
                    Action::ConfirmMove => {
                        if let Review::Move(plan) = &shown.review {
                            model.move_active(&shown.snapshot, live, plan)
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            };
            if !changed {
                return Outcome::NoChange;
            }
            if let Some(_changing) = self.begin_mutation() {
                self.retire_presentation();
            }
            let mounted = self
                .mount(window, current, labels, appearance, review)
                .is_some();
            return Outcome::Refresh {
                focus_stock_search: !mounted,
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
            let mut models = self.model.borrow_mut();
            let Some(model) = models.as_mut() else {
                return Outcome::NoChange;
            };
            match intent.action {
                Action::Open
                | Action::CreateSecond
                | Action::Switch(_)
                | Action::ReviewMerge
                | Action::ConfirmMerge
                | Action::ReviewMove
                | Action::ConfirmMove => Outcome::NoChange,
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
