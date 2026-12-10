//! Passive rounded backing for a native picker button. The original button
//! owns the full hit rectangle, text, focus ring, and accessible action.

use std::{cell::Cell, rc::Rc};

use cef::*;

const BANDS: usize = 7;

#[derive(Clone, Copy, Default)]
struct Face {
    color: u32,
    marked: bool,
    rounded: bool,
}

struct Paint {
    button: LabelButton,
    bands: Vec<Panel>,
    face: Cell<Face>,
}

#[derive(Clone)]
pub(super) struct RowShape {
    slot: Panel,
    paint: Rc<Paint>,
}

impl RowShape {
    pub(super) fn new(button: &LabelButton) -> Option<Self> {
        let mut bands = Vec::with_capacity(BANDS);
        for _ in 0..BANDS {
            let band = panel_create(None)?;
            band.set_enabled(0);
            band.set_focusable(0);
            bands.push(band);
        }
        let paint = Rc::new(Paint {
            button: button.clone(),
            bands,
            face: Cell::new(Face::default()),
        });
        let mut delegate = Slot::new(paint.clone());
        let slot = panel_create(Some(&mut delegate))?;
        slot.set_focusable(0);
        for band in &paint.bands {
            slot.add_child_view(Some(&mut View::from(band)));
        }
        // Last child is the same full-size, focusable native button. All
        // bands below it are paint-only and cannot take its click or focus.
        slot.add_child_view(Some(&mut View::from(button)));
        paint.paint(&View::from(&slot));
        Some(Self { slot, paint })
    }

    pub(super) fn attach(&self, parent: &Panel) {
        parent.add_child_view(Some(&mut View::from(&self.slot)));
    }

    pub(super) fn set_visible(&self, visible: bool) {
        let value = i32::from(visible);
        self.paint.button.set_visible(value);
        self.slot.set_visible(value);
    }

    pub(super) fn sync(&self, marked: bool, rounded: bool) {
        // Read the native label's configured color immediately after the
        // existing appearance pass, then keep its foreground and transfer
        // only the background to the passive backing.
        self.paint.face.set(Face {
            color: self.paint.button.background_color(),
            marked,
            rounded,
        });
        self.paint.layout(&self.slot.bounds());
        self.paint.paint(&View::from(&self.slot));
    }

    pub(super) fn selected_color(&self) -> Option<u32> {
        let face = self.paint.face.get();
        (face.marked && face.color >> 24 == 255).then_some(face.color)
    }

    pub(super) fn owns(&self, button: &LabelButton, panel: &Panel, window: &Window) -> bool {
        if window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || self.slot.is_valid() == 0
            || self.slot.is_drawn() == 0
        {
            return false;
        }
        let (
            Some(mut button_parent),
            Some(mut slot_parent),
            Some(button_window),
            Some(slot_window),
        ) = (
            button.parent_view(),
            self.slot.parent_view(),
            button.window(),
            self.slot.window(),
        )
        else {
            return false;
        };
        self.paint.button.is_same(Some(&mut View::from(button))) != 0
            && self.slot.is_same(Some(&mut button_parent)) != 0
            && panel.is_same(Some(&mut slot_parent)) != 0
            && window.is_same(Some(&mut View::from(&button_window))) != 0
            && window.is_same(Some(&mut View::from(&slot_window))) != 0
            && same_rect(&self.slot.bounds_in_screen(), &button.bounds_in_screen())
    }

    pub(super) fn shows_selected(&self, color: u32) -> bool {
        let local = self.slot.bounds();
        self.selected_color() == Some(color)
            && band_bounds(local.width, local.height, self.paint.face.get().rounded).is_some_and(
                |areas| {
                    self.paint.bands.iter().zip(areas).all(|(band, area)| {
                        band.is_drawn() != 0
                            && band.is_focusable() == 0
                            && band.is_enabled() == 0
                            && band
                                .parent_view()
                                .is_some_and(|mut parent| self.slot.is_same(Some(&mut parent)) != 0)
                            && band.background_color() == color
                            && same_rect(&band.bounds(), &area)
                    })
                },
            )
    }
}

impl Paint {
    fn layout(&self, bounds: &Rect) {
        let area = Rect {
            x: 0,
            y: 0,
            width: bounds.width,
            height: bounds.height,
        };
        if !same_rect(&self.button.bounds(), &area) {
            self.button.set_bounds(Some(&area));
        }
        let face = self.face.get();
        let Some(areas) = band_bounds(bounds.width, bounds.height, face.rounded) else {
            for band in &self.bands {
                band.set_visible(0);
            }
            return;
        };
        for (band, area) in self.bands.iter().zip(areas) {
            if !same_rect(&band.bounds(), &area) {
                band.set_bounds(Some(&area));
            }
            if band.is_visible() == 0 {
                band.set_visible(1);
            }
        }
    }

    fn paint(&self, slot: &View) {
        // Unmatched corner pixels are the original parent's chrome color,
        // not a baked black/white matte. Leave the native focus ring intact.
        if slot.background_color() != 0 {
            slot.set_background_color(0);
        }
        let color = self.face.get().color;
        for band in &self.bands {
            if band.background_color() != color {
                band.set_background_color(color);
            }
        }
        self.button.set_background_color(0);
    }
}

fn band_bounds(width: i32, height: i32, rounded: bool) -> Option<[Rect; BANDS]> {
    if width < 10 || height < 8 {
        return None;
    }
    Some(
        [
            (0, 1, 4),
            (1, 1, 2),
            (2, 1, 1),
            (3, height - 6, 0),
            (height - 3, 1, 1),
            (height - 2, 1, 2),
            (height - 1, 1, 4),
        ]
        .map(|(y, height, inset)| {
            let inset = if rounded { inset } else { 0 };
            Rect {
                x: inset,
                y,
                width: width - 2 * inset,
                height,
            }
        }),
    )
}

fn same_rect(left: &Rect, right: &Rect) -> bool {
    (left.x, left.y, left.width, left.height) == (right.x, right.y, right.width, right.height)
}

wrap_panel_delegate! {
    struct Slot {
        paint: Rc<Paint>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            self.paint.button.preferred_size()
        }

        fn on_layout_changed(&self, _view: Option<&mut View>, bounds: Option<&Rect>) {
            if let Some(bounds) = bounds {
                self.paint.layout(bounds);
            }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                self.paint.layout(&view.bounds());
                self.paint.paint(view);
            }
        }
    }

    impl PanelDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_backing_cuts_only_corners_and_keeps_full_center() {
        for (width, height) in [(204, 30), (304, 28), (304, 24)] {
            let bands = band_bounds(width, height, true).unwrap();
            assert_eq!(bands.each_ref().map(|r| r.x), [4, 2, 1, 0, 1, 2, 4]);
            assert_eq!(bands[3].width, width);
            assert_eq!(bands[3].height, height - 6);
            assert_eq!(bands[6].y, height - 1);
            let mut next = 0;
            for rect in bands {
                assert_eq!(rect.y, next);
                assert_eq!(rect.width + 2 * rect.x, width);
                next += rect.height;
            }
            assert_eq!(next, height);
        }
    }

    #[test]
    fn standard_wide_picker_keeps_its_original_rectangular_geometry() {
        let bands = band_bounds(884, 28, false).unwrap();
        assert!(bands.iter().all(|r| r.x == 0 && r.width == 884));
        assert!(band_bounds(9, 28, true).is_none());
        assert!(band_bounds(304, 7, true).is_none());
    }
}
