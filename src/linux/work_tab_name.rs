//! The caption on one mounted, window-local Work tabs presentation.
use super::*;

const MIN_WIDTH: i32 = 680;
const NAME_LIMIT: usize = 20;
const ACTION_WIDTH: i32 = 92;
const FIELD_LABEL: &str = "Work set name: up to 20 ASCII letters, digits, spaces or hyphens. Empty clears. This window only.";
const FIELD_HINT: &str = "20 max: ASCII letters, digits, spaces, hyphens. Blank clears.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Show,
    Apply,
    Cancel,
}

struct Draft {
    id: Rc<()>,
    revision: Cell<u64>,
    field: Textfield,
    apply: LabelButton,
    cancel: LabelButton,
}

pub(super) struct NameRow {
    tabs: Weak<Tabs>,
    serial: NonZeroU64,
    empty: bool,
    row: Panel,
    layout: BoxLayout,
    heading: LabelButton,
    name: LabelButton,
    group: Option<LabelButton>,
    merge: Option<LabelButton>,
    move_control: Option<LabelButton>,
    review_heading: Option<String>,
    draft: RefCell<Option<Rc<Draft>>>,
    retired: RefCell<Option<Rc<Draft>>>,
}

impl NameRow {
    pub(super) fn new(
        tabs: Weak<Tabs>,
        serial: NonZeroU64,
        empty: bool,
        group: Option<LabelButton>,
        merge: Option<LabelButton>,
        move_control: Option<LabelButton>,
        review_heading: Option<String>,
    ) -> Option<Self> {
        let row = panel_create(None)?;
        let layout = row.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 4,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut status = NameStatus::new();
        let heading = label_button_create(Some(&mut status), Some(&CefString::from("")))?;
        heading.set_focusable(0);
        heading.set_enabled(0);
        let name = action_button(tabs.clone(), serial, None, Edit::Show, "Name")?;
        name.set_accessible_name(Some(&CefString::from("Name this Work set")));
        name.set_visible(0);
        name.set_enabled(0);
        let mut view = View::from(&heading);
        row.add_child_view(Some(&mut view));
        layout.set_flex_for_view(Some(&mut view), 1);
        // Every stock fixed-width control remains anchored at the right.
        for control in [&move_control, &merge, &group].into_iter().flatten() {
            row.add_child_view(Some(&mut View::from(control)));
        }
        row.add_child_view(Some(&mut View::from(&name)));
        Some(Self {
            tabs,
            serial,
            empty,
            row,
            layout,
            heading,
            name,
            group,
            merge,
            move_control,
            review_heading,
            draft: RefCell::new(None),
            retired: RefCell::new(None),
        })
    }

    pub(super) fn attach(&self, panel: &Panel) {
        panel.add_child_view(Some(&mut View::from(&self.row)));
    }

    pub(super) fn group_parent(&self) -> Panel {
        self.row.clone()
    }

    pub(super) fn sync(
        &self,
        window: Option<&Window>,
        panel: &Panel,
        appearance: ChromeAppearance,
        name: Option<&str>,
    ) {
        let fits = window.is_some_and(fits);
        let restore = !fits
            && self.draft.borrow().as_ref().is_some_and(|draft| {
                draft.field.has_focus() != 0
                    || draft.apply.has_focus() != 0
                    || draft.cancel.has_focus() != 0
            });
        if !fits {
            self.scrub();
        }
        let editing = self.draft.borrow().is_some();
        let caption = match (fits, name, self.empty, self.review_heading.as_deref()) {
            (true, _, _, Some(heading)) => heading.to_owned(),
            // This heading is deliberately bounded independently of any web title.
            (true, Some(name), _, _) => format!("Work tabs: {name}"),
            (_, _, true, _) => "Work tabs: no marked tabs".to_owned(),
            _ => "Work tabs".to_owned(),
        };
        let text = CefString::from(caption.as_str());
        self.heading.set_text(Some(&text));
        self.heading.set_accessible_name(Some(&text));
        self.heading.set_visible(i32::from(!editing));
        self.name
            .set_enabled(i32::from(fits && !editing && self.review_heading.is_none()));
        self.name.set_visible(i32::from(fits && !editing));
        paint_label(appearance, &self.heading);
        appearance.apply_tab(&self.name, false);
        for control in [&self.merge, &self.group].into_iter().flatten() {
            let available = !editing && window.is_some_and(group_fits);
            control.set_enabled(i32::from(available));
            control.set_visible(i32::from(available));
            appearance.apply_tab(control, false);
        }
        if let Some(control) = &self.move_control {
            let available = !editing && window.is_some_and(move_fits);
            control.set_enabled(i32::from(available));
            control.set_visible(i32::from(available));
            appearance.apply_tab(control, false);
        }
        let draft = self.draft.borrow().clone();
        if let Some(draft) = draft {
            appearance.apply_tab(&draft.apply, false);
            appearance.apply_tab(&draft.cancel, false);
        }
        if restore
            && let Some(tabs) = self.tabs.upgrade()
            && let Some(picker) = tabs.work_picker()
        {
            let current = picker.open.try_borrow().is_ok_and(|open| {
                open.as_ref().is_some_and(|mounted| {
                    mounted.serial == self.serial
                        && same(&View::from(panel), &View::from(&mounted.panel))
                })
            });
            if current {
                picker.focus_back();
            }
        }
    }

    fn scrub(&self) {
        let Some(draft) = self.draft.borrow_mut().take() else {
            return;
        };
        // Escape and close can still be on a CEF input stack. Revoke and
        // scrub now, but detach only on a later deferred Name or panel mount.
        for view in [
            View::from(&draft.field),
            View::from(&draft.apply),
            View::from(&draft.cancel),
        ] {
            if child(&view, &View::from(&self.row)) {
                view.set_enabled(0);
                view.set_visible(0);
            }
        }
        if draft.field.is_valid() != 0 {
            draft.field.set_text(Some(&CefString::from("")));
            draft.field.clear_edit_history();
        }
        self.retired.replace(Some(draft));
    }

    pub(super) fn retire(&self) {
        self.scrub();
        self.name.set_enabled(0);
    }

    fn exact(
        &self,
        window: &Window,
        panel: &Panel,
        control: &Button,
        id: Option<&Rc<()>>,
        action: Edit,
    ) -> bool {
        let draft = self.draft.borrow().clone();
        let shown = match (action, id, draft.as_deref()) {
            (Edit::Show, None, None) => &self.name,
            (Edit::Apply, Some(id), Some(draft)) if Rc::ptr_eq(id, &draft.id) => &draft.apply,
            (Edit::Cancel, Some(id), Some(draft)) if Rc::ptr_eq(id, &draft.id) => &draft.cancel,
            _ => return false,
        };
        let c = View::from(control);
        window.is_active() != 0
            && window.is_closed() == 0
            && fits(window)
            && same(&c, &View::from(shown))
            && live_control(window, &c, &self.row)
            && child(&View::from(&self.row), &View::from(panel))
    }

    fn begin(
        &self,
        tabs: &Tabs,
        window: &Window,
        panel: &Panel,
        name: Option<&str>,
        caption: Option<&str>,
    ) -> Option<()> {
        let id = Rc::new(());
        let mut delegate = Editor::new(self.tabs.clone(), self.serial, id.clone());
        let field = textfield_create(Some(&mut delegate))?;
        let description = CefString::from(FIELD_LABEL);
        field.set_accessible_name(Some(&description));
        field.set_placeholder_text(Some(&CefString::from(FIELD_HINT)));
        field.set_text(Some(&CefString::from(name.unwrap_or_default())));
        field.clear_edit_history();
        let apply = action_button(
            self.tabs.clone(),
            self.serial,
            Some(id.clone()),
            Edit::Apply,
            "Apply",
        )?;
        let cancel = action_button(
            self.tabs.clone(),
            self.serial,
            Some(id.clone()),
            Edit::Cancel,
            "Cancel",
        )?;
        if self.draft.borrow().is_some() {
            return None;
        }
        let draft = Rc::new(Draft {
            id,
            revision: Cell::new(0),
            field,
            apply,
            cancel,
        });
        let old = self.retired.borrow_mut().take();
        if let Some(old) = old {
            for mut view in [
                View::from(&old.field),
                View::from(&old.apply),
                View::from(&old.cancel),
            ] {
                if child(&view, &View::from(&self.row)) {
                    self.row.remove_child_view(Some(&mut view));
                }
            }
        }
        self.draft.replace(Some(draft.clone()));
        let mut field = View::from(&draft.field);
        self.row.add_child_view(Some(&mut field));
        self.layout.set_flex_for_view(Some(&mut field), 1);
        self.row.add_child_view(Some(&mut View::from(&draft.apply)));
        self.row
            .add_child_view(Some(&mut View::from(&draft.cancel)));
        self.sync(Some(window), panel, tabs.work_picker_appearance(), caption);
        window.layout();
        Some(())
    }

    fn focus_heading(&self, window: &Window) -> bool {
        // The heading has no activation delegate. Move focus before hiding the
        // old command so a held Return cannot reach a newly exposed command.
        self.heading.set_visible(1);
        self.heading.set_enabled(1);
        self.heading.set_focusable(1);
        window.layout();
        let heading = View::from(&self.heading);
        if live_control(window, &heading, &self.row) {
            self.heading.request_focus();
        }
        if self.heading.has_focus() != 0 && live_control(window, &heading, &self.row) {
            return true;
        }
        self.heading.set_focusable(0);
        self.heading.set_enabled(0);
        self.heading.set_visible(0);
        window.layout();
        false
    }

    fn current_field(&self, window: &Window, field: &Textfield, id: &Rc<()>) -> Option<Rc<Draft>> {
        let draft = self.draft.borrow().as_ref()?.clone();
        (Rc::ptr_eq(id, &draft.id)
            && same(&View::from(field), &View::from(&draft.field))
            && live_control(window, &View::from(field), &self.row))
        .then_some(draft)
    }
}

fn fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= MIN_WIDTH
}

fn child(view: &View, parent: &View) -> bool {
    view.is_valid() != 0
        && view
            .parent_view()
            .is_some_and(|actual| same(&actual, parent))
}

fn live_control(window: &Window, view: &View, parent: &Panel) -> bool {
    if !child(view, &View::from(parent))
        || view.is_drawn() == 0
        || view.is_enabled() == 0
        || !view
            .window()
            .is_some_and(|actual| same(&View::from(&actual), &View::from(window)))
    {
        return false;
    }
    let bounds = view.bounds_in_screen();
    let client = window.client_area_bounds_in_screen();
    bounds.width > 0
        && bounds.height > 0
        && bounds.x >= client.x
        && bounds.y >= client.y
        && bounds.x.saturating_add(bounds.width) <= client.x.saturating_add(client.width)
        && bounds.y.saturating_add(bounds.height) <= client.y.saturating_add(client.height)
}

fn checked_name(input: &str) -> Option<Option<String>> {
    if input.len() > NAME_LIMIT
        || !input
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b' ' | b'-'))
    {
        return None;
    }
    let name = input.trim();
    Some((!name.is_empty()).then(|| name.to_owned()))
}

fn read_name(field: &Textfield) -> Option<Option<String>> {
    let raw = field.text();
    let units: Option<&sys::_cef_string_utf16_t> = (&raw).into();
    if units.is_some_and(|units| units.length > NAME_LIMIT) {
        return None;
    }
    checked_name(&CefString::from(&raw).to_string())
}

fn name_scope(
    picker: &WorkPicker,
    serial: NonZeroU64,
    context: &Context,
) -> Option<(Rc<NameRow>, Panel)> {
    if picker.projecting.get() || picker.invalidated.get() {
        return None;
    }
    let shown = picker.open.try_borrow().ok()?;
    let shown = shown.as_ref()?;
    (shown.serial == serial
        && &shown.source == context
        && child(&View::from(&shown.panel), &View::from(&picker.host)))
    .then(|| (shown.name.clone(), shown.panel.clone()))
}

fn action_button(
    tabs: Weak<Tabs>,
    serial: NonZeroU64,
    id: Option<Rc<()>>,
    action: Edit,
    title: &str,
) -> Option<LabelButton> {
    let mut delegate = NameAction::new(tabs, serial, id, action);
    let title = CefString::from(title);
    let button = label_button_create(Some(&mut delegate), Some(&title))?;
    button.set_focusable(1);
    button.set_accessible_name(Some(&title));
    Some(button)
}

wrap_button_delegate! {
    struct NameStatus {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 240, height: CONTROL_HEIGHT }
        }

        fn on_blur(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_focusable(0);
                view.set_enabled(0);
            }
        }
    }
    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct NameAction {
        tabs: Weak<Tabs>,
        serial: NonZeroU64,
        id: Option<Rc<()>>,
        action: Edit,
    }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: ACTION_WIDTH, height: CONTROL_HEIGHT }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 { return; }
            let Some((tabs, button)) = self.tabs.upgrade().zip(button) else { return; };
            let Some(window) = button.window() else { return; };
            let Some((picker, context)) = tabs.work_picker().zip(tabs.work_picker_context(&window)) else { return; };
            let Some((row, panel)) = name_scope(&picker, self.serial, &context) else { return; };
            if !row.exact(&window, &panel, button, self.id.as_ref(), self.action)
                || picker.pending.borrow().is_some()
            { return; }
            let revision = row.draft.borrow().as_ref().map(|draft| draft.revision.get());
            if revision == Some(u64::MAX) { return; }
            let ticket = Rc::new(());
            picker.pending.replace(Some(ticket.clone()));
            let receipt = NameReceipt {
                serial: self.serial,
                context,
                id: self.id.clone(),
                action: self.action,
                revision,
            };
            let mut task = CommitName::new(
                self.tabs.clone(), window, button.clone(), receipt, ticket.clone(),
            );
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                picker.take(&ticket);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct Editor {
        tabs: Weak<Tabs>,
        serial: NonZeroU64,
        id: Rc<()>,
    }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 230, height: CONTROL_HEIGHT }
        }
    }
    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            let Some((tabs, field)) = self.tabs.upgrade().zip(field) else { return; };
            let Some(window) = field.window() else { return; };
            let Some((picker, context)) = tabs.work_picker().zip(tabs.work_picker_context(&window)) else { return; };
            if let Some((row, _)) = name_scope(&picker, self.serial, &context)
                && let Some(draft) = row.current_field(&window, field, &self.id)
                && field.has_focus() != 0
            {
                draft.revision.set(draft.revision.get().saturating_add(1));
            }
        }
        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            // Only the separate Apply control commits. Keep stock picker Escape.
            i32::from(field.zip(event).is_some_and(|(field, event)| {
                field.has_focus() != 0 && field.is_drawn() != 0 && event.windows_key_code == 13
            }))
        }
    }
}

#[derive(Clone)]
struct NameReceipt {
    serial: NonZeroU64,
    context: Context,
    id: Option<Rc<()>>,
    action: Edit,
    revision: Option<u64>,
}

wrap_task! {
    struct CommitName {
        tabs: Weak<Tabs>,
        window: Window,
        source: Button,
        receipt: NameReceipt,
        ticket: Rc<()>,
    }
    impl Task {
        fn execute(&self) {
            let receipt = &self.receipt;
            if currently_on(ThreadId::UI) == 0 { return; }
            let Some(tabs) = self.tabs.upgrade() else { return; };
            let Some(picker) = tabs.work_picker() else { return; };
            if !picker.take(&self.ticket) || tabs.work_picker_context(&self.window).as_ref() != Some(&receipt.context) {
                return;
            }
            let Some((row, panel)) = name_scope(&picker, receipt.serial, &receipt.context) else { return; };
            let current = || row.exact(&self.window, &panel, &self.source, receipt.id.as_ref(), receipt.action);
            if !current() { return; }
            if receipt.action == Edit::Show {
                let name = picker.name();
                let caption = picker.caption();
                let Some(changing) = picker.begin_mutation() else { return; };
                row.begin(&tabs, &self.window, &panel, name.as_deref(), caption.as_deref());
                drop(changing);
                if !fits(&self.window)
                    || tabs.work_picker_context(&self.window).as_ref() != Some(&receipt.context)
                    || name_scope(&picker, receipt.serial, &receipt.context)
                        .is_none_or(|(actual, _)| !Rc::ptr_eq(&actual, &row))
                {
                    row.scrub();
                    let still_mounted = picker.open.try_borrow().is_ok_and(|open| {
                        open.as_ref().is_some_and(|shown| Rc::ptr_eq(&shown.name, &row))
                    });
                    if still_mounted {
                        tabs.dismiss_work_picker(&self.window);
                    }
                    return;
                }
                let draft = row.draft.borrow().clone();
                if let Some(draft) = draft
                    && row.current_field(&self.window, &draft.field, &draft.id).is_some()
                {
                    draft.field.request_focus();
                }
                return;
            }
            let Some(draft) = row.draft.borrow().clone() else { return; };
            if Some(draft.revision.get()) != receipt.revision || draft.revision.get() == u64::MAX {
                return;
            }
            let name = if receipt.action == Edit::Apply {
                if row.current_field(&self.window, &draft.field, &draft.id).is_none() { return; }
                let Some(name) = read_name(&draft.field) else {
                    if current() { draft.field.request_focus(); }
                    return;
                };
                if !picker.can_name(&receipt.context, receipt.serial, name.as_deref()) {
                    if current() { draft.field.request_focus(); }
                    return;
                }
                Some(name)
            } else {
                None
            };
            if !current()
                || Some(draft.revision.get()) != receipt.revision
                || tabs.work_picker_context(&self.window).as_ref() != Some(&receipt.context)
                || name_scope(&picker, receipt.serial, &receipt.context)
                    .is_none_or(|(actual, _)| !Rc::ptr_eq(&actual, &row))
            { return; }
            // Terminal revision: the exact old buttons are now inert even if
            // CEF refuses focus. Leave them mounted with no Apply/Cancel and
            // keep the Name action hidden until the existing Escape path.
            draft.revision.set(u64::MAX);
            if !row.focus_heading(&self.window)
                || !current()
                || tabs.work_picker_context(&self.window).as_ref() != Some(&receipt.context)
                || name_scope(&picker, receipt.serial, &receipt.context)
                    .is_none_or(|(actual, _)| !Rc::ptr_eq(&actual, &row))
            { return; }
            if let Some(name) = name
                && picker.save_name(&receipt.context, receipt.serial, name).is_none()
            {
                return;
            }
            row.scrub();
            if name_scope(&picker, receipt.serial, &receipt.context).is_some_and(|(actual, _)| Rc::ptr_eq(&actual, &row))
                && tabs.work_picker_context(&self.window).as_ref() == Some(&receipt.context)
            {
                let name = picker.caption();
                row.sync(Some(&self.window), &panel, tabs.work_picker_appearance(), name.as_deref());
                self.window.layout();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::checked_name;

    #[test]
    fn caption_has_no_url_syntax_and_blank_clears() {
        assert_eq!(checked_name("   "), Some(None));
        assert_eq!(
            checked_name(" Atlas 2-Notes "),
            Some(Some("Atlas 2-Notes".to_owned()))
        );
        assert_eq!(checked_name("https://example.invalid"), None);
        assert_eq!(checked_name("x\ny"), None);
        assert_eq!(checked_name("é"), None);
        assert_eq!(checked_name(&"W".repeat(20)), Some(Some("W".repeat(20))));
        assert_eq!(checked_name(&"W".repeat(21)), None);
    }
}
