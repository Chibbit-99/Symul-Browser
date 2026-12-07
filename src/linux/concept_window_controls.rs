//! Native caption controls and one inert drag gutter for a future concept row.
//! HostWindow must choose frameless at creation; this module never changes it.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

use cef::*;

use super::window_lifetime_host::WindowOwner;

const CONTROL_GROUP: i32 = 1801;
const MINIMIZE: i32 = 1802;
const MAXIMIZE: i32 = 1803;
const CLOSE: i32 = 1804;
const RESIZE_MARGIN: i32 = 6;
const MIN_DRAG_WIDTH: i32 = 16;
const MIN_DRAG_HEIGHT: i32 = 12;
const MAX_TITLE_CHILDREN: usize = 16;

#[derive(Clone, Copy)]
enum Command {
    Minimize,
    ToggleMaximize,
    Close,
}

impl Command {
    fn id(self) -> i32 {
        match self {
            Self::Minimize => MINIMIZE,
            Self::ToggleMaximize => MAXIMIZE,
            Self::Close => CLOSE,
        }
    }

    fn presentation(self, maximized: bool) -> (&'static str, &'static str) {
        match self {
            Self::Minimize => ("−", "Minimize window"),
            Self::ToggleMaximize if maximized => ("❐", "Restore window"),
            Self::ToggleMaximize => ("□", "Maximize window"),
            Self::Close => ("×", "Close window"),
        }
    }
}

pub(super) struct ConceptWindowControls {
    owner: Weak<WindowOwner>,
    panel: Panel,
    maximize: LabelButton,
    maximized_label: Cell<bool>,
    drag: Cell<Option<HitRect>>,
}

impl ConceptWindowControls {
    pub(super) fn build(owner: &Rc<WindowOwner>) -> Option<Self> {
        if currently_on(ThreadId::UI) == 0 || !owner.is_normal() {
            return None;
        }
        let owner = Rc::downgrade(owner);
        let panel = panel_create(None)?;
        panel.set_id(CONTROL_GROUP);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 2,
            cross_axis_alignment: AxisAlignment::CENTER,
            ..BoxLayoutSettings::default()
        }))?;

        let minimize = make_button(owner.clone(), Command::Minimize)?;
        let maximize = make_button(owner.clone(), Command::ToggleMaximize)?;
        let close = make_button(owner.clone(), Command::Close)?;
        for button in [&minimize, &maximize, &close] {
            panel.add_child_view(Some(&mut View::from(button)));
        }
        Some(Self {
            owner,
            panel,
            maximize,
            maximized_label: Cell::new(false),
            drag: Cell::new(None),
        })
    }

    pub(super) fn view(&self) -> View {
        View::from(&self.panel)
    }

    /// Refresh after actual window-state changes, not from an assumed result
    /// of calling maximize or restore.
    pub(super) fn refresh(&self, window: &Window) {
        if !self.presented(window) {
            return;
        }
        let maximized = window.is_maximized() != 0;
        if self.maximized_label.replace(maximized) != maximized {
            name_button(&self.maximize, Command::ToggleMaximize, maximized);
        }
    }

    /// Clear before reflow, mode changes or closing/hiding the concept row.
    /// Never run this after CEF has destroyed the Window.
    pub(super) fn clear_drag(&self, window: &Window) {
        if owns_window(&self.owner, window) {
            self.apply_drag(window, None);
        }
    }

    /// Invoke only in the opted-in frameless HostWindow, after the native
    /// layout has settled. Supply the dedicated, empty host-built gutter
    /// and suspend while any modal/overlay owns its input. No page or
    /// renderer may supply these Views or their geometry.
    pub(super) fn sync_caption_drag(
        &self,
        window: &Window,
        titlebar: &Panel,
        gutter: &View,
        suspended: bool,
    ) {
        if !owns_window(&self.owner, window) {
            return;
        }
        let next = if self.presented(window)
            && !suspended
            && window.is_fullscreen() == 0
            && window.is_minimized() == 0
        {
            caption_bounds(window, titlebar, &self.panel, gutter)
        } else {
            None
        };
        self.apply_drag(window, next);
    }

    fn presented(&self, window: &Window) -> bool {
        owns_window(&self.owner, window)
            && self.panel.is_drawn() != 0
            && window.view_for_id(CONTROL_GROUP).is_some_and(|peer| {
                peer.is_same(Some(&mut View::from(&self.panel))) != 0
            })
    }

    fn apply_drag(&self, window: &Window, next: Option<HitRect>) {
        if self.drag.replace(next) == next {
            return;
        }
        if let Some(rect) = next {
            let regions = [DraggableRegion {
                bounds: rect.into(),
                draggable: 1,
            }];
            window.set_draggable_regions(Some(&regions));
        } else {
            window.set_draggable_regions(None);
        }
    }
}

fn owns_window(owner: &Weak<WindowOwner>, window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && owner
            .upgrade()
            .is_some_and(|owner| owner.is_normal() && owner.owns(window))
}

fn make_button(owner: Weak<WindowOwner>, command: Command) -> Option<LabelButton> {
    let mut delegate = CaptionButton::new(owner, command);
    let label = CefString::from(command.presentation(false).0);
    let button = label_button_create(Some(&mut delegate), Some(&label))?;
    button.set_id(command.id());
    button.set_focusable(1);
    name_button(&button, command, false);
    Some(button)
}

fn name_button(button: &LabelButton, command: Command, maximized: bool) {
    let (text, name) = command.presentation(maximized);
    button.set_text(Some(&CefString::from(text)));
    let accessible = CefString::from(name);
    button.set_accessible_name(Some(&accessible));
    button.set_tooltip_text(Some(&accessible));
}

wrap_button_delegate! {
    struct CaptionButton {
        owner: Weak<WindowOwner>,
        command: Command,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 28, height: 28 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 28, height: 28 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let Some(button) = button else { return };
            if button.is_valid() == 0 || button.is_drawn() == 0 || button.is_enabled() == 0 {
                return;
            }
            let Some(window) = button.window() else { return };
            if !owns_window(&self.owner, &window) || window.is_minimized() != 0 {
                return;
            }
            let (Some(group), Some(mut parent), Some(expected)) = (
                window.view_for_id(CONTROL_GROUP),
                button.parent_view(),
                window.view_for_id(self.command.id()),
            ) else {
                return;
            };
            if group.is_same(Some(&mut parent)) == 0
                || expected.is_same(Some(&mut View::from(&*button))) == 0
            {
                return;
            }
            match self.command {
                Command::Minimize if window.is_fullscreen() == 0 => window.minimize(),
                Command::ToggleMaximize if window.is_fullscreen() == 0 => {
                    if window.is_maximized() != 0 {
                        window.restore();
                    } else {
                        window.maximize();
                    }
                }
                // Normal CEF close, including HostWindow's beforeunload gate.
                Command::Close => window.close(),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HitRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl HitRect {
    fn right(self) -> Option<i32> {
        self.x.checked_add(self.width)
    }

    fn bottom(self) -> Option<i32> {
        self.y.checked_add(self.height)
    }

    fn sound(self) -> bool {
        self.width > 0 && self.height > 0 && self.right().is_some() && self.bottom().is_some()
    }

    fn contains(self, other: Self) -> bool {
        self.sound()
            && other.sound()
            && other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    fn overlaps(self, other: Self) -> bool {
        self.sound()
            && other.sound()
            && Some(self.x) < other.right()
            && Some(other.x) < self.right()
            && Some(self.y) < other.bottom()
            && Some(other.y) < self.bottom()
    }
}

impl From<HitRect> for Rect {
    fn from(rect: HitRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

fn measured(view: &View, window: &Window) -> Option<HitRect> {
    if view.is_valid() == 0 || view.is_attached() == 0 || view.is_drawn() == 0 {
        return None;
    }
    let view_window = view.window()?;
    if window.is_same(Some(&mut View::from(&view_window))) == 0 {
        return None;
    }
    let size = view.size();
    let mut origin = Point { x: 0, y: 0 };
    if view.convert_point_to_window(Some(&mut origin)) == 0 {
        return None;
    }
    let rect = HitRect {
        x: origin.x,
        y: origin.y,
        width: size.width,
        height: size.height,
    };
    rect.sound().then_some(rect)
}

fn safe_gutter(
    client: Size,
    titlebar: HitRect,
    gutter: HitRect,
    siblings: &[HitRect],
) -> Option<HitRect> {
    let client_rect = HitRect {
        x: 0,
        y: 0,
        width: client.width,
        height: client.height,
    };
    let interior = HitRect {
        x: RESIZE_MARGIN,
        y: RESIZE_MARGIN,
        width: client.width.checked_sub(RESIZE_MARGIN * 2)?,
        height: client.height.checked_sub(RESIZE_MARGIN * 2)?,
    };
    if titlebar.x != 0
        || titlebar.y != 0
        || titlebar.width != client.width
        || !client_rect.contains(titlebar)
        || !titlebar.contains(gutter)
        || !interior.contains(gutter)
        || gutter.width < MIN_DRAG_WIDTH
        || gutter.height < MIN_DRAG_HEIGHT
        || siblings.len() >= MAX_TITLE_CHILDREN
        || siblings
            .iter()
            .any(|sibling| !titlebar.contains(*sibling) || gutter.overlaps(*sibling))
    {
        return None;
    }
    Some(gutter)
}

fn caption_bounds(
    window: &Window,
    titlebar: &Panel,
    controls: &Panel,
    gutter: &View,
) -> Option<HitRect> {
    let title = View::from(titlebar);
    let mut title_parent = title.parent_view()?;
    let mut gutter_parent = gutter.parent_view()?;
    let mut control_parent = controls.parent_view()?;
    if window.is_same(Some(&mut title_parent)) == 0
        || title.is_same(Some(&mut gutter_parent)) == 0
        || title.is_same(Some(&mut control_parent)) == 0
        || gutter.is_focusable() != 0
        || gutter.as_panel()?.child_view_count() != 0
    {
        return None;
    }
    let client = window.client_area_bounds_in_screen();
    let title_bounds = measured(&title, window)?;
    let gutter_bounds = measured(gutter, window)?;
    let count = titlebar.child_view_count();
    if !(2..=MAX_TITLE_CHILDREN).contains(&count) {
        return None;
    }
    let mut sibling_bounds = Vec::with_capacity(count - 1);
    let mut found_gutter = false;
    for index in 0..count {
        let mut child = titlebar.child_view_at(i32::try_from(index).ok()?)?;
        if gutter.is_same(Some(&mut child)) != 0 {
            found_gutter = true;
        } else if child.is_drawn() != 0 {
            sibling_bounds.push(measured(&child, window)?);
        }
    }
    if !found_gutter {
        return None;
    }
    safe_gutter(
        Size { width: client.width, height: client.height },
        title_bounds,
        gutter_bounds,
        &sibling_bounds,
    )
}

#[cfg(test)]
#[path = "concept_window_controls_fixture.rs"]
mod fixture;
