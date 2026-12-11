//! Read-only address identity in the native browser menu.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::{BUTTON_HEIGHT, ChromeAppearance, PANEL_ID};
use crate::linux::{site_receipt::MAX_IDENTITY_LINES, tabs::Tabs};

const PAGE_INFO_ID: i32 = 951;
const MIDDLE_INFO_ID: i32 = 953;
const BUTTON_WIDTH: i32 = 112;
// The six existing actions occupy 600px including gaps and insets. Add
// this 112px action, its 6px gap and the existing pair of 8px margins as
// headroom. Do not displace any of the narrower menu controls.
const MIN_WIDE_WIDTH: i32 = 600 + 6 + BUTTON_WIDTH + 2 * 8;
// Existing Appearance actions fit in 417px. Reserve the new 112px
// action, its 6px gap, and a further 25px for the existing native layout.
const MIN_MIDDLE_WIDTH: i32 = 417 + 6 + BUTTON_WIDTH + 25;

const CAPTION: &str = "Page info";
const NAME: &str = "Page and app info";
const STATUS_HEIGHT: i32 = 28;
const STATUS_TEXT: &str = concat!(
    "Symul ",
    env!("CARGO_PKG_VERSION"),
    "  Linux developer preview"
);

#[derive(Clone, Copy, Eq, PartialEq)]
enum Slot {
    Wide,
    Middle,
}

impl Slot {
    fn at_width(width: i32) -> Option<Self> {
        match width {
            width if width >= MIN_WIDE_WIDTH => Some(Self::Wide),
            width if width >= MIN_MIDDLE_WIDTH => Some(Self::Middle),
            _ => None,
        }
    }

    fn id(self) -> i32 {
        match self {
            Self::Wide => PAGE_INFO_ID,
            Self::Middle => MIDDLE_INFO_ID,
        }
    }

    fn fits(self, window: &Window) -> bool {
        Self::at_width(window.client_area_bounds_in_screen().width) == Some(self)
    }
}

#[derive(Clone)]
pub(super) struct Disclosure {
    button: LabelButton,
    middle_row: Panel,
    middle: Rc<RefCell<Option<LabelButton>>>,
    appearance: Rc<Cell<ChromeAppearance>>,
    tabs: Weak<Tabs>,
    details: Panel,
    summary: LabelButton,
    site: Rc<SiteRows>,
}

// These Labels own no browser handles or document lease. Clearing them also
// retires any still-unpublished snapshot in a reentrant Views callback.
struct SiteRows {
    epoch: Cell<u64>,
    labels: [LabelButton; MAX_IDENTITY_LINES],
}

impl SiteRows {
    fn clear(&self) -> bool {
        self.epoch.set(self.epoch.get().saturating_add(1));
        let mut changed = false;
        for label in &self.labels {
            changed |= label.is_visible() != 0;
            label.set_visible(0);
            label.set_text(Some(&CefString::from("")));
            label.set_accessible_name(Some(&CefString::from("")));
        }
        changed
    }
}

impl Disclosure {
    pub(super) fn build(
        action_row: &Panel,
        middle_row: &Panel,
        tabs: Weak<Tabs>,
        appearance: ChromeAppearance,
    ) -> Option<Self> {
        let details = panel_create(None)?;
        details.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            inside_border_insets: Insets {
                top: 2,
                left: 8,
                bottom: 2,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut summary_delegate = DisclosureText::new();
        let summary = label_button_create(
            Some(&mut summary_delegate),
            Some(&CefString::from(STATUS_TEXT)),
        )?;
        summary.set_enabled(0);
        summary.set_focusable(0);
        summary.set_horizontal_alignment(HorizontalAlignment::LEFT);
        details.add_child_view(Some(&mut View::from(&summary)));
        let mut labels = Vec::with_capacity(MAX_IDENTITY_LINES);
        for _ in 0..MAX_IDENTITY_LINES {
            let mut delegate = DisclosureText::new();
            let label = label_button_create(Some(&mut delegate), Some(&CefString::from("")))?;
            label.set_enabled(0);
            label.set_focusable(0);
            label.set_horizontal_alignment(HorizontalAlignment::LEFT);
            label.set_font_list(Some(&CefString::from("Arial, 11px")));
            label.set_visible(0);
            details.add_child_view(Some(&mut View::from(&label)));
            labels.push(label);
        }
        let site = Rc::new(SiteRows {
            epoch: Cell::new(0),
            labels: labels.try_into().ok()?,
        });
        details.set_visible(0);

        let button = build_button(Slot::Wide, &details, &site, &tabs)?;
        action_row.add_child_view(Some(&mut View::from(&button)));
        Some(Self {
            button,
            middle_row: middle_row.clone(),
            middle: Rc::default(),
            appearance: Rc::new(Cell::new(appearance)),
            tabs,
            details,
            summary,
            site,
        })
    }

    pub(super) fn attach_details(&self, menu: &Panel) {
        menu.add_child_view(Some(&mut View::from(&self.details)));
    }

    pub(super) fn clear_identity(&self) -> bool {
        self.details.is_visible() != 0 && self.site.clear()
    }

    pub(super) fn has_focus(&self) -> bool {
        self.button.has_focus() != 0
            || self.middle.try_borrow().is_ok_and(|button| {
                button.as_ref().is_some_and(|button| button.has_focus() != 0)
            })
    }

    pub(super) fn sync_fit(&self, window: &Window) -> bool {
        let Ok(mut middle) = self.middle.try_borrow_mut() else {
            return false;
        };
        let wide_fits = Slot::Wide.fits(window);
        let middle_fits = Slot::Middle.fits(window);
        if (self.button.is_visible() != 0) == wide_fits && middle.is_some() == middle_fits {
            return false;
        }

        self.clear_details();
        self.button.set_enabled(i32::from(wide_fits));
        self.button.set_visible(i32::from(wide_fits));
        if let Some(old) = middle.take() {
            // Never re-enable or reparent this instance. A release queued
            // before resize cannot address the fresh projected control.
            old.set_enabled(0);
            old.set_visible(0);
            self.middle_row.remove_child_view(Some(&mut View::from(&old)));
        }
        if middle_fits
            && let Some(button) = self.mount_middle(window)
        {
            *middle = Some(button);
        }
        true
    }

    fn mount_middle(&self, window: &Window) -> Option<LabelButton> {
        let menu = window.view_for_id(PANEL_ID)?;
        if menu.is_visible() == 0
            || window.view_for_id(MIDDLE_INFO_ID).is_some()
            || !self.middle_row.parent_view().is_some_and(|mut parent| {
                menu.is_same(Some(&mut parent)) != 0
            })
        {
            return None;
        }
        let button = build_button(Slot::Middle, &self.details, &self.site, &self.tabs)?;
        self.middle_row.add_child_view(Some(&mut View::from(&button)));
        if !Slot::Middle.fits(window)
            || !window.view_for_id(MIDDLE_INFO_ID).is_some_and(|view| {
                view.is_same(Some(&mut View::from(&button))) != 0
            })
        {
            self.middle_row.remove_child_view(Some(&mut View::from(&button)));
            return None;
        }
        self.appearance.get().apply_tab(&button, false);
        button.set_visible(1);
        button.set_enabled(1);
        Some(button)
    }

    fn clear_details(&self) {
        self.site.clear();
        self.details.set_visible(0);
        self.button.set_accessible_name(Some(&CefString::from(NAME)));
    }

    pub(super) fn reset(&self) {
        self.clear_details();
        if let Ok(middle) = self.middle.try_borrow()
            && let Some(button) = middle.as_ref()
        {
            button.set_accessible_name(Some(&CefString::from(NAME)));
        }
    }

    pub(super) fn paint(&self, appearance: ChromeAppearance) {
        self.appearance.set(appearance);
        appearance.apply_tab(&self.button, false);
        if let Ok(middle) = self.middle.try_borrow()
            && let Some(button) = middle.as_ref()
        {
            appearance.apply_tab(button, false);
        }
        appearance.apply_tab_strip(&self.details);
        appearance.apply_tab(&self.summary, false);
        // The summary is an inert native label-button. Explicitly match the
        // disabled foreground to the same light/dark canvas rather than
        // relying on a toolkit's disabled text color being legible.
        let canvas = self.details.background_color();
        let text = if ((canvas >> 16) & 0xff) >= 128 {
            0xff252138
        } else {
            0xfff3effe
        };
        self.summary.set_text_color(ButtonState::DISABLED, text);
        for label in &self.site.labels {
            appearance.apply_tab(label, false);
            label.set_text_color(ButtonState::DISABLED, text);
        }
    }
}

fn build_button(
    slot: Slot,
    details: &Panel,
    site: &Rc<SiteRows>,
    tabs: &Weak<Tabs>,
) -> Option<LabelButton> {
    let mut delegate = InfoButton::new(details.clone(), Rc::clone(site), tabs.clone(), slot);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(CAPTION)))?;
    button.set_id(slot.id());
    button.set_focusable(1);
    button.set_enabled(0);
    button.set_visible(0);
    button.set_accessible_name(Some(&CefString::from(NAME)));
    Some(button)
}

wrap_button_delegate! {
    struct DisclosureText {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 252, height: STATUS_HEIGHT }
        }
    }

    impl ButtonDelegate {}
}

wrap_button_delegate! {
    struct InfoButton {
        // This sibling does not retain a Button, Window, or menu delegate.
        details: Panel,
        site: Rc<SiteRows>,
        tabs: Weak<Tabs>,
        slot: Slot,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: BUTTON_WIDTH, height: BUTTON_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            if currently_on(ThreadId::UI) == 0
                || button.is_valid() == 0
                || button.is_enabled() == 0
                || button.is_drawn() == 0
            {
                return;
            }
            let Some(window) = button.window() else { return };
            if window.is_valid() == 0
                || window.is_closed() != 0
                || window.is_active() == 0
                || !self.slot.fits(&window)
            {
                return;
            }
            let Some(projected) = window.view_for_id(self.slot.id()) else { return };
            let Some(menu) = window.view_for_id(PANEL_ID) else { return };
            let Some(mut details_parent) = self.details.parent_view() else { return };
            let Some(mut row_parent) = button.parent_view().and_then(|row| row.parent_view()) else {
                return;
            };
            if menu.is_visible() == 0
                || menu.is_drawn() == 0
                || projected.is_same(Some(&mut View::from(&*button))) == 0
                || menu.is_same(Some(&mut details_parent)) == 0
                || menu.is_same(Some(&mut row_parent)) == 0
            {
                return;
            }

            let opening = self.details.is_visible() == 0;
            self.site.clear();
            let epoch = self.site.epoch.get();
            let accessible_name = if opening {
                CefString::from(format!("{NAME}. {STATUS_TEXT}").as_str())
            } else {
                CefString::from(NAME)
            };
            self.details.set_visible(i32::from(opening));
            button.set_accessible_name(Some(&accessible_name));
            if opening
                && epoch != u64::MAX
                && let Some(tabs) = self.tabs.upgrade()
                && let Some(snapshot) = tabs.page_info(&window)
            {
                // Prepare hidden labels, then check the same exact receipt and
                // presentation again before showing anything. A navigation,
                // tab switch, menu close or active-window change retires epoch.
                let lines = snapshot.identity.lines();
                let mut count = 0;
                for (label, line) in self.site.labels.iter().zip(lines) {
                    let line = CefString::from(line.as_str());
                    label.set_text(Some(&line));
                    label.set_accessible_name(Some(&line));
                    count += 1;
                }
                if self.site.epoch.get() == epoch
                    && self.slot.fits(&window)
                    && menu.is_drawn() != 0
                    && self.details.is_drawn() != 0
                    && tabs.page_info(&window).as_ref() == Some(&snapshot)
                    && self.site.epoch.get() == epoch
                {
                    for label in &self.site.labels[..count] {
                        if self.site.epoch.get() != epoch {
                            break;
                        }
                        label.set_visible(1);
                    }
                } else {
                    self.site.clear();
                }
            }
            window.layout();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Slot;

    #[test]
    fn page_info_uses_exactly_one_slot_only_where_the_control_fits() {
        for width in [0, 320, 559] {
            assert!(Slot::at_width(width).is_none());
        }
        for width in [560, 632, 733] {
            assert!(Slot::at_width(width) == Some(Slot::Middle));
        }
        for width in [734, 900] {
            assert!(Slot::at_width(width) == Some(Slot::Wide));
        }
        assert_ne!(Slot::Middle.id(), Slot::Wide.id());
    }
}
