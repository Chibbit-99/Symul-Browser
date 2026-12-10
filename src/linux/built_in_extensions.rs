//! Bundled Symul add-ons. No browser profile, scripts, permissions or loaders.
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::{appearance::ChromeAppearance, window_lifetime_host::WindowOwner};

pub(super) const CLOSE_EXTENSIONS: i32 = 6200;
const PANEL: i32 = 6201;
const ACTIONS: i32 = 6202;
const STATUS: i32 = 6203;
const TOGGLE: i32 = 6204;
const CLOSE: i32 = 6205;
const READOUT: i32 = 6206;
const DETAILS: i32 = 6207;
const REFERENCE: i32 = 6208;
const MAX_NATIVE_DIMENSION: i32 = 16_384;
const ROW_HEIGHT: i32 = 28;
const BEFORE_PANEL_UNAVAILABLE: &str = "Viewport before panel: unavailable";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ViewportSize {
    width: i32,
    height: i32,
}

impl ViewportSize {
    pub(super) fn from_native(width: i32, height: i32) -> Option<Self> {
        let limits = 1..=MAX_NATIVE_DIMENSION;
        (limits.contains(&width) && limits.contains(&height)).then_some(Self { width, height })
    }

    fn label(self) -> String {
        format!("Viewport: {} × {} DIP", self.width, self.height)
    }

    fn comparison_label(self, reference: Self) -> String {
        format!(
            "{} · Reference {} × {} DIP · Change {:+} × {:+} DIP",
            self.label(),
            reference.width,
            reference.height,
            self.width - reference.width,
            self.height - reference.height,
        )
    }

    fn before_panel_label(size: Option<Self>) -> String {
        size.map_or_else(
            || BEFORE_PANEL_UNAVAILABLE.to_owned(),
            |size| {
                format!(
                    "Viewport before panel: {} × {} DIP",
                    size.width, size.height
                )
            },
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AddOn {
    ViewportSize,
}

struct Bundled {
    id: AddOn,
    name: &'static str,
    description: &'static str,
}

const BUNDLED: [Bundled; 1] = [Bundled {
    id: AddOn::ViewportSize,
    name: "Viewport Size",
    description: "Native content-view size in device-independent pixels",
}];

#[derive(Default)]
struct Registry {
    viewport_enabled: bool,
    reference: Option<ViewportSize>,
}

impl Registry {
    fn enabled(&self, addon: AddOn) -> bool {
        match addon {
            AddOn::ViewportSize => self.viewport_enabled,
        }
    }

    fn toggle(&mut self, addon: AddOn) {
        match addon {
            AddOn::ViewportSize => {
                self.viewport_enabled = !self.viewport_enabled;
                if !self.viewport_enabled {
                    self.reference = None;
                }
            }
        }
    }

    fn set_reference(&mut self, size: ViewportSize) {
        if self.enabled(AddOn::ViewportSize) {
            self.reference = Some(size);
        }
    }

    fn readout(&self, size: Option<ViewportSize>) -> Option<String> {
        if !self.enabled(AddOn::ViewportSize) {
            return None;
        }
        Some(match (size, self.reference) {
            (Some(size), Some(reference)) => size.comparison_label(reference),
            (Some(size), None) => size.label(),
            (None, _) => "Viewport: unavailable".to_owned(),
        })
    }
}

type Measure = dyn Fn(&Window) -> Option<ViewportSize>;
type RestoreFocus = dyn Fn(&Window);

struct Driver {
    owner: Weak<WindowOwner>,
    measure: Box<Measure>,
    restore_focus: Box<RestoreFocus>,
    appearance: ChromeAppearance,
    registry: RefCell<Registry>,
    detail: LabelButton,
    readout: RefCell<Option<LabelButton>>,
    last_text: RefCell<Option<String>>,
    generation: Cell<u64>,
    lease: Cell<Option<u64>>,
    pending: Cell<bool>,
}

pub(super) struct BuiltInExtensions {
    driver: Rc<Driver>,
    panel: Panel,
    status: Panel,
    actions_layout: BoxLayout,
}

impl BuiltInExtensions {
    pub(super) fn build(
        owner: Weak<WindowOwner>,
        measure: impl Fn(&Window) -> Option<ViewportSize> + 'static,
        restore_focus: impl Fn(&Window) + 'static,
        appearance: ChromeAppearance,
    ) -> Option<Self> {
        let panel = column(PANEL, appearance)?;
        let provenance = display("Built-in Symul extension", appearance)?;
        let detail = display(BEFORE_PANEL_UNAVAILABLE, appearance)?;
        let unsupported = display("Chrome extensions aren't supported", appearance)?;
        let actions = panel_create(None)?;
        actions.set_id(ACTIONS);
        let actions_layout = actions.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let details = panel_create(None)?;
        details.set_id(DETAILS);
        let details_layout = details.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut detail_view = View::from(&detail);
        details.add_child_view(Some(&mut detail_view));
        details_layout.set_flex_for_view(Some(&mut detail_view), 1);
        panel.add_child_view(Some(&mut View::from(&provenance)));
        panel.add_child_view(Some(&mut View::from(&actions)));
        panel.add_child_view(Some(&mut View::from(&details)));
        panel.add_child_view(Some(&mut View::from(&unsupported)));
        panel.set_visible(0);

        let status = column(STATUS, appearance)?;
        status.set_visible(0);
        Some(Self {
            driver: Rc::new(Driver {
                owner,
                measure: Box::new(measure),
                restore_focus: Box::new(restore_focus),
                appearance,
                registry: RefCell::new(Registry::default()),
                detail,
                readout: RefCell::new(None),
                last_text: RefCell::new(None),
                generation: Cell::new(0),
                lease: Cell::new(None),
                pending: Cell::new(false),
            }),
            panel,
            status,
            actions_layout,
        })
    }

    // Mount in the trusted shell, exactly before the actual direct content
    // body. Never add either view to a renderer or a second owned window.
    pub(super) fn attach_before(&self, window: &Window, body: &View) -> bool {
        if !self.driver.owns(window)
            || self.panel.is_attached() != 0
            || self.status.is_attached() != 0
            || window.view_for_id(PANEL).is_some()
            || window.view_for_id(STATUS).is_some()
        {
            return false;
        }
        let Some(index) = (0..window.child_view_count())
            .filter_map(|index| i32::try_from(index).ok())
            .find(|&index| {
                window
                    .child_view_at(index)
                    .is_some_and(|mut child| body.is_same(Some(&mut child)) != 0)
            })
        else {
            return false;
        };
        window.add_child_view_at(Some(&mut View::from(&self.panel)), index);
        window.add_child_view_at(Some(&mut View::from(&self.status)), index + 1);
        self.registered(window)
    }

    fn registered(&self, window: &Window) -> bool {
        self.driver.owns(window)
            && [(PANEL, &self.panel), (STATUS, &self.status)]
                .into_iter()
                .all(|(id, view)| {
                    window.view_for_id(id).is_some_and(|mut registered| {
                        View::from(view).is_same(Some(&mut registered)) != 0
                    })
                })
    }

    pub(super) fn toggle_panel(&self, window: &Window) -> bool {
        if !self.registered(window) || window.is_active() == 0 {
            return false;
        }
        if self.driver.lease.get().is_some() {
            return self.dismiss_panel(window, true);
        }
        let Some(generation) = self.driver.generation.get().checked_add(1) else {
            return false;
        };
        let (Some(actions), Some(details)) = (
            registered_child(window, ACTIONS, PANEL),
            registered_child(window, DETAILS, PANEL),
        ) else {
            return false;
        };
        if window.view_for_id(REFERENCE).is_some() {
            return false;
        }
        let Some(toggle) = action_button(&self.driver, generation, Action::Toggle) else {
            return false;
        };
        let Some(close) = action_button(&self.driver, generation, Action::Close) else {
            return false;
        };
        let Some(reference) = action_button(&self.driver, generation, Action::Reference) else {
            return false;
        };
        let Some(title) = display(BUNDLED[0].name, self.driver.appearance) else {
            return false;
        };
        // Capture once before this panel changes the measured BrowserView.
        // The host measure verifies the exact active, drawn BrowserView.
        let before_panel = if self.panel.is_visible() == 0 {
            (self.driver.measure)(window)
        } else {
            None
        };
        show_label(
            &self.driver.detail,
            &ViewportSize::before_panel_label(before_panel),
        );
        let mut title_view = View::from(&title);
        actions.add_child_view(Some(&mut title_view));
        self.actions_layout
            .set_flex_for_view(Some(&mut title_view), 1);
        actions.add_child_view(Some(&mut View::from(&toggle)));
        actions.add_child_view(Some(&mut View::from(&close)));
        details.add_child_view(Some(&mut View::from(&reference)));
        self.driver.generation.set(generation);
        self.driver.lease.set(Some(generation));
        self.driver.update_toggle(window);
        self.panel.set_visible(1);
        window.set_accelerator(CLOSE_EXTENSIONS, 27, 0, 0, 0, 1);
        window.layout();
        if self
            .driver
            .source(window, &View::from(&toggle), generation, Action::Toggle)
        {
            toggle.request_focus();
        }
        true
    }

    // Host deactivation must retire the actual clicked children, not only
    // their pending task, so a held pointer can't act on reactivation.
    pub(super) fn dismiss_panel(&self, window: &Window, restore_focus: bool) -> bool {
        self.driver.dismiss(window, restore_focus)
    }

    // Call after ordinary host layout or active-view changes; never relayout
    // here, and let unavailable/stale views be represented by None.
    pub(super) fn refresh(&self, window: &Window) {
        self.driver.refresh(window);
    }
}

fn column(id: i32, appearance: ChromeAppearance) -> Option<Panel> {
    let panel = panel_create(None)?;
    panel.set_id(id);
    panel.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 0,
        between_child_spacing: 2,
        cross_axis_alignment: AxisAlignment::STRETCH,
        inside_border_insets: Insets {
            top: 3,
            left: 8,
            bottom: 3,
            right: 8,
        },
        ..BoxLayoutSettings::default()
    }))?;
    appearance.apply_tab_strip(&panel);
    Some(panel)
}

fn show_label(button: &LabelButton, text: &str) {
    let text = CefString::from(text);
    button.set_text(Some(&text));
    button.set_accessible_name(Some(&text));
}

fn display(text: &str, appearance: ChromeAppearance) -> Option<LabelButton> {
    let mut delegate = Display::new();
    let label = label_button_create(Some(&mut delegate), Some(&CefString::from(text)))?;
    label.set_focusable(0);
    label.set_enabled(0);
    label.set_horizontal_alignment(HorizontalAlignment::LEFT);
    appearance.apply_tab(&label, false);
    label.set_text_color(ButtonState::DISABLED, appearance.concept().text);
    Some(label)
}

fn registered_child(window: &Window, id: i32, parent_id: i32) -> Option<Panel> {
    let child = window.view_for_id(id)?;
    let expected = window.view_for_id(parent_id)?;
    let mut parent = child.parent_view()?;
    (expected.is_same(Some(&mut parent)) != 0)
        .then(|| child.as_panel())
        .flatten()
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Action {
    Toggle,
    Close,
    Reference,
}

impl Action {
    fn id(self) -> i32 {
        match self {
            Self::Toggle => TOGGLE,
            Self::Close => CLOSE,
            Self::Reference => REFERENCE,
        }
    }

    fn container(self) -> i32 {
        match self {
            Self::Toggle | Self::Close => ACTIONS,
            Self::Reference => DETAILS,
        }
    }
}

fn action_button(driver: &Rc<Driver>, generation: u64, action: Action) -> Option<LabelButton> {
    let mut delegate = ActionButton::new(Rc::downgrade(driver), generation, action);
    let caption = match action {
        Action::Reference => "Set reference",
        Action::Toggle | Action::Close => "Close",
    };
    let label = label_button_create(Some(&mut delegate), Some(&CefString::from(caption)))?;
    label.set_id(action.id());
    label.set_focusable(1);
    if action == Action::Reference {
        let name = CefString::from("Set the current viewport as the width and height reference");
        label.set_accessible_name(Some(&name));
        label.set_tooltip_text(Some(&name));
        label.set_enabled(0);
        label.set_visible(0);
    }
    driver.appearance.apply_tab(&label, false);
    Some(label)
}

impl Driver {
    fn owns(&self, window: &Window) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.owns(window) && window.is_closed() == 0)
    }

    fn source(&self, window: &Window, source: &View, generation: u64, action: Action) -> bool {
        if !self.owns(window)
            || window.is_active() == 0
            || self.lease.get() != Some(generation)
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || source.id() != action.id()
            || (action == Action::Reference
                && !self.registry.borrow().enabled(AddOn::ViewportSize))
        {
            return false;
        }
        let (Some(actions), Some(mut parent), Some(mut exact)) = (
            registered_child(window, action.container(), PANEL),
            source.parent_view(),
            window.view_for_id(action.id()),
        ) else {
            return false;
        };
        View::from(&actions).is_same(Some(&mut parent)) != 0
            && source.is_same(Some(&mut exact)) != 0
    }

    fn dismiss(&self, window: &Window, restore_focus: bool) -> bool {
        if !self.owns(window) || self.lease.take().is_none() {
            return false;
        }
        self.pending.set(false);
        window.remove_accelerator(CLOSE_EXTENSIONS);
        if let Some(panel) = window.view_for_id(PANEL) {
            panel.set_visible(0);
        }
        show_label(&self.detail, BEFORE_PANEL_UNAVAILABLE);
        if let Some(actions) = registered_child(window, ACTIONS, PANEL) {
            actions.remove_all_child_views();
        }
        if let (Some(details), Some(mut reference)) = (
            registered_child(window, DETAILS, PANEL),
            window.view_for_id(REFERENCE),
        ) && reference
            .parent_view()
            .is_some_and(|mut parent| details.is_same(Some(&mut parent)) != 0)
        {
            details.remove_child_view(Some(&mut reference));
        }
        window.layout();
        if restore_focus && window.is_active() != 0 {
            (self.restore_focus)(window);
        }
        true
    }

    fn update_toggle(&self, window: &Window) {
        let enabled = self.registry.borrow().enabled(BUNDLED[0].id);
        if let Some(toggle) = window
            .view_for_id(TOGGLE)
            .and_then(|v| v.as_button())
            .and_then(|button| button.as_label_button())
        {
            let verb = if enabled { "Disable" } else { "Enable" };
            toggle.set_text(Some(&CefString::from(verb)));
            let access = format!("{verb} {}. {}", BUNDLED[0].name, BUNDLED[0].description);
            toggle.set_accessible_name(Some(&CefString::from(access.as_str())));
        }
        if let Some(reference) = window.view_for_id(REFERENCE) {
            reference.set_enabled(i32::from(enabled));
            reference.set_visible(i32::from(enabled));
        }
    }

    fn set_reference(&self, window: &Window, source: &View, generation: u64) {
        let Some(measured) = (self.measure)(window) else {
            return;
        };
        // The owned measurement cannot be used after this exact control or
        // panel is retired. Updating the label never relayouts the content.
        if !self.source(window, source, generation, Action::Reference) {
            return;
        }
        self.registry.borrow_mut().set_reference(measured);
        self.refresh(window);
    }

    fn set_viewport_enabled(&self, window: &Window) {
        let Some(host) = window.view_for_id(STATUS).and_then(|view| view.as_panel()) else {
            return;
        };
        let addon = BUNDLED[0].id;
        if self.registry.borrow().enabled(addon) {
            self.registry.borrow_mut().toggle(addon);
            self.readout.borrow_mut().take();
            self.last_text.borrow_mut().take();
            host.set_visible(0);
            host.remove_all_child_views();
        } else {
            let Some(readout) = display("Viewport: unavailable", self.appearance) else {
                return;
            };
            self.registry.borrow_mut().toggle(addon);
            readout.set_id(READOUT);
            host.add_child_view(Some(&mut View::from(&readout)));
            self.readout.replace(Some(readout));
            host.set_visible(1);
        }
        self.update_toggle(window);
        window.layout();
        self.refresh(window);
    }

    fn refresh(&self, window: &Window) {
        if !self.owns(window) || !self.registry.borrow().enabled(AddOn::ViewportSize) {
            return;
        }
        let size = (self.measure)(window);
        let Some(text) = self.registry.borrow().readout(size) else {
            return;
        };
        let Some(label) = self.readout.borrow().clone() else {
            return;
        };
        let Some(mut live) = window.view_for_id(READOUT) else {
            return;
        };
        if View::from(&label).is_same(Some(&mut live)) == 0 {
            return;
        }
        if self.last_text.borrow().as_ref() != Some(&text) {
            show_label(&label, text.as_str());
            self.last_text.replace(Some(text));
        }
    }
}

wrap_button_delegate! {
    struct Display {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1, height: ROW_HEIGHT }
        }
    }
    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct ActionButton {
        driver: Weak<Driver>,
        generation: u64,
        action: Action,
    }
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            let width = if self.action == Action::Reference { 122 } else { 80 };
            Size { width, height: ROW_HEIGHT }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(driver), Some(button)) = (self.driver.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            let source = View::from(&*button);
            if !driver.source(&window, &source, self.generation, self.action)
                || driver.pending.replace(true)
            {
                return;
            }
            let mut task = Commit::new(self.driver.clone(), self.generation, self.action, window, source);
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                driver.pending.set(false);
            }
        }
    }
}

wrap_task! {
    struct Commit {
        driver: Weak<Driver>,
        generation: u64,
        action: Action,
        window: Window,
        source: View,
    }
    impl Task {
        fn execute(&self) {
            let Some(driver) = self.driver.upgrade() else { return };
            if driver.lease.get() != Some(self.generation) || !driver.pending.replace(false)
                || !driver.source(&self.window, &self.source, self.generation, self.action)
            {
                return;
            }
            match self.action {
                Action::Toggle => driver.set_viewport_enabled(&self.window),
                Action::Close => { driver.dismiss(&self.window, true); }
                Action::Reference => {
                    driver.set_reference(&self.window, &self.source, self.generation);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_default_live_size_and_window_separation() {
        let mut first = Registry::default();
        let other = Registry::default();
        let one = ViewportSize::from_native(652, 452);
        let two = ViewportSize::from_native(552, 512);
        assert_eq!(first.readout(one), None);
        first.toggle(BUNDLED[0].id);
        assert_eq!(
            first.readout(one).as_deref(),
            Some("Viewport: 652 × 452 DIP")
        );
        assert_eq!(
            first.readout(two).as_deref(),
            Some("Viewport: 552 × 512 DIP")
        );
        assert_eq!(
            first.readout(None).as_deref(),
            Some("Viewport: unavailable")
        );
        assert_eq!(other.readout(two), None);
        first.toggle(BUNDLED[0].id);
        assert_eq!(first.readout(two), None);
    }

    #[test]
    fn comparison_is_explicit_window_local_and_cleared_by_disabling() {
        let mut first = Registry::default();
        let mut other = Registry::default();
        let reference = ViewportSize::from_native(648, 379).unwrap();
        let measured = ViewportSize::from_native(528, 443);
        first.set_reference(reference); // Disabled: cannot install a reference.
        first.toggle(AddOn::ViewportSize);
        other.toggle(AddOn::ViewportSize);
        assert_eq!(first.readout(measured), other.readout(measured));
        first.set_reference(reference);
        assert_eq!(
            first.readout(Some(reference)).as_deref(),
            Some("Viewport: 648 × 379 DIP · Reference 648 × 379 DIP · Change +0 × +0 DIP"),
        );
        assert_eq!(
            first.readout(measured).as_deref(),
            Some("Viewport: 528 × 443 DIP · Reference 648 × 379 DIP · Change -120 × +64 DIP"),
        );
        let unavailable = first.readout(None);
        assert_eq!(unavailable.as_deref(), Some("Viewport: unavailable"));
        let independent = other.readout(measured);
        assert_eq!(independent.as_deref(), Some("Viewport: 528 × 443 DIP"));
        first.toggle(AddOn::ViewportSize);
        assert_eq!(first.readout(measured), None);
        first.toggle(AddOn::ViewportSize);
        assert_eq!(first.readout(measured), other.readout(measured));
    }

    #[test]
    fn the_panel_snapshot_label_never_claims_a_missing_size() {
        assert_eq!(
            ViewportSize::before_panel_label(ViewportSize::from_native(648, 537)),
            "Viewport before panel: 648 × 537 DIP"
        );
        assert_eq!(
            ViewportSize::before_panel_label(ViewportSize::from_native(0, 537)),
            "Viewport before panel: unavailable"
        );
    }

    #[test]
    fn invalid_native_measurements_never_turn_into_a_size() {
        for (width, height) in [(0, 10), (10, 0), (-1, 30), (20, 32_000), (i32::MAX, 17)] {
            assert!(ViewportSize::from_native(width, height).is_none());
        }
    }
}
