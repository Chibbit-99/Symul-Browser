//! The wide browser's left rail. These controls project the existing Chrome
//! tab identities; the adjacent deck continues to own the mounted browsers.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;

use super::{appearance::ConceptColors, tabs::Tabs};

pub(super) const WIDTH: i32 = 168;
const ROW_HEIGHT: i32 = 32;
const ROW_INSET: i32 = 8;
const ROW_WIDTH: i32 = WIDTH - 2 * ROW_INSET;
const CLOSE_WIDTH: i32 = 26;
const PAGE_MARK_EDGE: usize = 16;

// Rows hold an inset card instead of tinting the entire native button. These
// bands are painted behind the original 32px hit controls; no band is a button.
const ROUNDED_ROW: [(i32, i32, i32); 7] = [
    (0, 1, 5),
    (1, 1, 3),
    (2, 2, 1),
    (4, 24, 0),
    (28, 2, 1),
    (30, 1, 3),
    (31, 1, 5),
];
const CLOSE_PILL: [(i32, i32, i32); 3] = [(2, 2, 2), (4, 24, 0), (28, 2, 2)];

#[derive(Clone, Copy)]
struct RowPaint {
    colors: ConceptColors,
    selected: bool,
}

impl RowPaint {
    fn background(self, state: ButtonState, close: bool) -> u32 {
        let hot = matches!(state, ButtonState::HOVERED | ButtonState::PRESSED);
        if close && self.selected && hot {
            self.colors.border
        } else if self.selected {
            self.colors.toolbar
        } else if !close && hot {
            self.colors.hover
        } else {
            self.colors.titlebar
        }
    }
}

struct Plate {
    bands: Vec<(Panel, Rect)>,
}

impl Plate {
    fn new(left: i32, width: i32, bands: &[(i32, i32, i32)]) -> Option<Self> {
        let mut views = Vec::with_capacity(bands.len());
        for &(y, height, inset) in bands {
            let band = panel_create(None)?;
            band.set_focusable(0);
            band.set_enabled(0);
            views.push((
                band,
                Rect {
                    x: left + inset,
                    y,
                    width: width - 2 * inset,
                    height,
                },
            ));
        }
        Some(Self { bands: views })
    }

    fn attach(&self, slot: &Panel) {
        // These paint-only siblings are below the full input panel.
        for (band, bounds) in &self.bands {
            let mut band = View::from(band);
            slot.add_child_view(Some(&mut band));
            band.set_bounds(Some(bounds));
        }
    }

    fn restore_bounds(&self) {
        for (band, bounds) in &self.bands {
            let actual = band.bounds();
            if (actual.x, actual.y, actual.width, actual.height)
                != (bounds.x, bounds.y, bounds.width, bounds.height)
            {
                band.set_bounds(Some(bounds));
            }
        }
    }

    fn fill(&self, color: u32) {
        for (band, _) in &self.bands {
            if band.background_color() != color {
                band.set_background_color(color);
            }
        }
    }
}

struct RowChrome {
    face: Plate,
    close_pill: Plate,
    current: Cell<Option<RowPaint>>,
    select_state: Cell<ButtonState>,
    close_state: Cell<ButtonState>,
    icon_tone: Cell<Option<u32>>,
}

impl RowChrome {
    fn new() -> Option<Self> {
        Some(Self {
            face: Plate::new(0, ROW_WIDTH, &ROUNDED_ROW)?,
            close_pill: Plate::new(ROW_WIDTH - CLOSE_WIDTH, CLOSE_WIDTH, &CLOSE_PILL)?,
            current: Cell::new(None),
            select_state: Cell::new(ButtonState::NORMAL),
            close_state: Cell::new(ButtonState::DISABLED),
            icon_tone: Cell::new(None),
        })
    }

    fn paint(&self) {
        let Some(style) = self.current.get() else {
            return;
        };
        self.face
            .fill(style.background(self.select_state.get(), false));
        let close = self.close_state.get();
        let close_hot = matches!(close, ButtonState::HOVERED | ButtonState::PRESSED);
        self.close_pill.fill(if style.selected && close_hot {
            style.colors.border
        } else {
            0
        });
    }
}

#[derive(Clone)]
struct Row {
    id: TabId,
    slot: Panel,
    panel: Panel,
    select: LabelButton,
    close: LabelButton,
    paint: Rc<RowChrome>,
}

pub(super) struct Rail {
    panel: Panel,
    rows: RefCell<Vec<Row>>,
    epoch: Cell<u64>,
    refresh: Cell<bool>,
    icons: RefCell<Option<(u32, Image, Image)>>,
    tabs: Weak<Tabs>,
}

impl Rail {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Rc<Self>> {
        let mut delegate = RailSize::new();
        let panel = panel_create(Some(&mut delegate))?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 4,
            inside_border_insets: Insets {
                top: ROW_INSET,
                left: ROW_INSET,
                right: ROW_INSET,
                ..Insets::default()
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        panel.set_visible(0);
        Some(Rc::new(Self {
            panel,
            rows: RefCell::new(Vec::new()),
            epoch: Cell::new(0),
            refresh: Cell::new(false),
            icons: RefCell::new(None),
            tabs,
        }))
    }

    pub(super) fn attach(&self, body: &Panel) {
        body.add_child_view(Some(&mut View::from(&self.panel)));
    }

    pub(super) fn show(&self, show: bool, colors: ConceptColors) {
        self.panel.set_background_color(colors.titlebar);
        if (self.panel.is_visible() != 0) != show {
            self.epoch.set(self.epoch.get().saturating_add(1));
            if !show {
                self.refresh.set(true);
            }
            self.panel.set_visible(i32::from(show));
        }
    }

    fn new_row(&self, id: TabId) -> Option<Row> {
        let paint = Rc::new(RowChrome::new()?);
        let mut slot_delegate = RailRowSlot::new(paint.clone());
        let slot = panel_create(Some(&mut slot_delegate))?;
        paint.face.attach(&slot);
        paint.close_pill.attach(&slot);

        let mut controls_delegate = TransparentRailControls::new();
        let panel = panel_create(Some(&mut controls_delegate))?;
        panel.set_background_color(0);
        slot.add_child_view(Some(&mut View::from(&panel)));
        panel.set_bounds(Some(&Rect {
            x: 0,
            y: 0,
            width: ROW_WIDTH,
            height: ROW_HEIGHT,
        }));
        let layout = panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let mut choose_delegate = RailButton::new(self.tabs.clone(), id, false, paint.clone());
        let select = label_button_create(Some(&mut choose_delegate), Some(&CefString::from("")))?;
        select.set_focusable(1);
        select.set_horizontal_alignment(HorizontalAlignment::LEFT);
        select.set_font_list(Some(&CefString::from("Arial, 13px")));
        select.set_insets(Some(&Insets {
            left: ROW_INSET,
            right: 4,
            ..Insets::default()
        }));
        select.set_background_color(0);
        let mut select_view = View::from(&select);
        panel.add_child_view(Some(&mut select_view));
        layout.set_flex_for_view(Some(&mut select_view), 1);

        let mut close_delegate = RailButton::new(self.tabs.clone(), id, true, paint.clone());
        let close = label_button_create(Some(&mut close_delegate), Some(&CefString::from("×")))?;
        close.set_focusable(1);
        close.set_horizontal_alignment(HorizontalAlignment::CENTER);
        close.set_background_color(0);
        close.set_visible(0);
        close.set_enabled(0);
        close.set_accessible_name(Some(&CefString::from("Close current tab")));
        close.set_tooltip_text(Some(&CefString::from("Close current tab")));
        panel.add_child_view(Some(&mut View::from(&close)));

        Some(Row {
            id,
            slot,
            panel,
            select,
            close,
            paint,
        })
    }

    pub(super) fn present(
        &self,
        ordered: &[(TabId, String)],
        active: Option<TabId>,
        colors: ConceptColors,
    ) {
        let old = self.rows.borrow().clone();
        let refresh = self.refresh.get();
        if refresh
            || old
                .iter()
                .map(|row| row.id)
                .ne(ordered.iter().map(|(id, _)| *id))
        {
            let Some(rows) = ordered
                .iter()
                .map(|(id, _)| {
                    if refresh {
                        self.new_row(*id)
                    } else {
                        old.iter()
                            .find(|row| row.id == *id)
                            .cloned()
                            .or_else(|| self.new_row(*id))
                    }
                })
                .collect::<Option<Vec<_>>>()
            else {
                return;
            };
            self.epoch.set(self.epoch.get().saturating_add(1));
            *self.rows.borrow_mut() = rows.clone();
            self.refresh.set(false);
            for retired in old
                .iter()
                .filter(|old| refresh || !rows.iter().any(|new| new.id == old.id))
            {
                retired.select.set_enabled(0);
                retired.close.set_enabled(0);
                self.panel
                    .remove_child_view(Some(&mut View::from(&retired.slot)));
            }
            for (index, row) in rows.iter().enumerate() {
                let index = index as i32;
                let mut view = View::from(&row.slot);
                if view.parent_view().is_none() {
                    self.panel.add_child_view_at(Some(&mut view), index);
                } else if !self.at_index(index, &mut view) {
                    self.panel.reorder_child_view(Some(&mut view), index);
                }
            }
        }
        let icons = self.row_icons(colors.text);
        let rows = self.rows.borrow().clone();
        for (pos, (row, (id, title))) in rows.iter().zip(ordered).enumerate() {
            let attached = row.id == *id && self.row_at(pos as i32, row);
            let selected = attached && Some(*id) == active;
            let caption = caption(title);
            let name = if selected {
                format!("{caption}, selected tab")
            } else {
                format!("Switch to tab: {caption}")
            };
            row.paint.current.set(Some(RowPaint { colors, selected }));
            row.slot.set_background_color(colors.titlebar);
            row.select
                .set_text(Some(&CefString::from(caption.as_str())));
            if row.paint.icon_tone.get() != Some(colors.text)
                || row.select.image(ButtonState::NORMAL).is_none()
            {
                if let Some((mut normal, mut disabled)) = icons.clone() {
                    row.select.set_image(ButtonState::NORMAL, Some(&mut normal));
                    row.select
                        .set_image(ButtonState::DISABLED, Some(&mut disabled));
                    row.paint.icon_tone.set(Some(colors.text));
                } else {
                    // A failed optional glyph must leave the real title legible.
                    row.select.set_image(ButtonState::NORMAL, None);
                    row.select.set_image(ButtonState::DISABLED, None);
                    row.paint.icon_tone.set(None);
                }
            }
            row.select
                .set_accessible_name(Some(&CefString::from(name.as_str())));
            row.select.set_enabled_text_colors(colors.text);
            row.select.set_enabled(i32::from(attached));
            row.close.set_enabled_text_colors(colors.text);
            row.close.set_enabled(i32::from(selected));
            row.close.set_visible(i32::from(selected));
            row.paint.select_state.set(row.select.state());
            row.paint.close_state.set(row.close.state());
            row.paint.paint();
        }
    }

    fn row_icons(&self, tone: u32) -> Option<(Image, Image)> {
        if let Some((current, normal, disabled)) = self.icons.borrow().as_ref()
            && *current == tone
        {
            return Some((normal.clone(), disabled.clone()));
        }
        // One neutral local mark per palette and state, shared by every row.
        let normal = page_mark(tone, 188)?;
        let disabled = page_mark(tone, 89)?;
        *self.icons.borrow_mut() = Some((tone, normal.clone(), disabled.clone()));
        Some((normal, disabled))
    }

    fn row_at(&self, index: i32, row: &Row) -> bool {
        self.at_index(index, &mut View::from(&row.slot))
            && row
                .panel
                .parent_view()
                .is_some_and(|mut parent| row.slot.is_same(Some(&mut parent)) != 0)
    }

    fn at_index(&self, index: i32, view: &mut View) -> bool {
        view.parent_view()
            .is_some_and(|mut parent| self.panel.is_same(Some(&mut parent)) != 0)
            && self
                .panel
                .child_view_at(index)
                .is_some_and(|child| child.is_same(Some(view)) != 0)
    }

    pub(super) fn owned_hit(
        &self,
        window: &Window,
        id: TabId,
        index: usize,
        hit: &Button,
        close: bool,
    ) -> Option<u64> {
        let epoch = self.epoch.get();
        if epoch == u64::MAX
            || self.refresh.get()
            || self.panel.is_drawn() == 0
            || hit.is_drawn() == 0
            || hit.is_enabled() == 0
            || hit.is_valid() == 0
        {
            return None;
        }
        let row = self.rows.try_borrow().ok()?.get(index)?.clone();
        if row.id != id
            || !self.row_at(index as i32, &row)
            || !self
                .panel
                .window()
                .is_some_and(|actual| window.is_same(Some(&mut View::from(&actual))) != 0)
        {
            return None;
        }
        let expected = if close { row.close } else { row.select };
        (hit.is_same(Some(&mut View::from(&expected))) != 0
            && hit
                .parent_view()
                .is_some_and(|mut parent| row.panel.is_same(Some(&mut parent)) != 0))
        .then_some(epoch)
    }
}

fn page_mark_pixel(x: f32, y: f32) -> bool {
    // A small tab glyph, not a favicon, trust badge, or letter from page data.
    let frame = (3.0..13.0).contains(&x) && (3.0..13.0).contains(&y);
    let hollow = (4.4..11.6).contains(&x) && (5.3..11.6).contains(&y);
    frame && !hollow
}

fn page_mark(color: u32, opacity: u8) -> Option<Image> {
    let image = image_create()?;
    let [_, red, green, blue] = color.to_be_bytes();
    for scale in [1, 2] {
        let edge = PAGE_MARK_EDGE * scale;
        let mut pixels = Vec::with_capacity(edge * edge * 4);
        for y in 0..edge {
            for x in 0..edge {
                let mut ink = 0_u16;
                for sy in [0.125, 0.375, 0.625, 0.875] {
                    for sx in [0.125, 0.375, 0.625, 0.875] {
                        if page_mark_pixel(
                            (x as f32 + sx) / scale as f32,
                            (y as f32 + sy) / scale as f32,
                        ) {
                            ink += 1;
                        }
                    }
                }
                let alpha = ((ink * u16::from(opacity) + 8) / 16) as u8;
                pixels.extend_from_slice(&[red, green, blue, alpha]);
            }
        }
        if image.add_bitmap(
            scale as f32,
            edge as i32,
            edge as i32,
            ColorType::RGBA_8888,
            AlphaType::POSTMULTIPLIED,
            Some(&pixels),
        ) == 0
        {
            return None;
        }
    }
    Some(image)
}

fn caption(title: &str) -> String {
    let text: String = title
        .chars()
        .filter(|ch| {
            !ch.is_control()
                && !matches!(
                    ch,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(42)
        .collect();
    if text.trim().is_empty() {
        "Untitled tab".to_owned()
    } else {
        text
    }
}

wrap_panel_delegate! {
    struct RailSize {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            // CEF discards preferred sizes with either dimension zero.
            // The parent stretches height; a real row height keeps the
            // non-flex rail's width independent of its child layout.
            Size {
                width: WIDTH,
                height: ROW_HEIGHT,
            }
        }
    }
    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct RailRowSlot {
        paint: Rc<RowChrome>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: ROW_WIDTH, height: ROW_HEIGHT }
        }

        fn on_layout_changed(&self, _view: Option<&mut View>, new_bounds: Option<&Rect>) {
            if new_bounds.is_some_and(|b| b.width == ROW_WIDTH && b.height == ROW_HEIGHT) {
                // CEF's default FillLayout first expands all children to the
                // slot. Restore only the passive paint bands after that pass.
                // The real input panel remains full-width and native.
                self.paint.face.restore_bounds();
                self.paint.close_pill.restore_bounds();
            }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let (Some(view), Some(paint)) = (view, self.paint.current.get()) {
                // Native theme application clears explicit backgrounds;
                // restore the slot and plates after its children are themed.
                view.set_background_color(paint.colors.titlebar);
                self.paint.paint();
            }
        }
    }

    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct TransparentRailControls {}

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(0);
            }
        }
    }

    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct RailButton {
        tabs: Weak<Tabs>,
        id: TabId,
        close: bool,
        paint: Rc<RowChrome>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: if self.close { CLOSE_WIDTH } else { 64 }, height: ROW_HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view
                && let Some(button) = view.as_button()
            {
                button.set_background_color(0);
                if let (Some(label), Some(paint)) =
                    (button.as_label_button(), self.paint.current.get())
                {
                    label.set_enabled_text_colors(paint.colors.text);
                }
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_state_changed(&self, button: Option<&mut Button>) {
            if let Some(button) = button {
                let state = if self.close {
                    &self.paint.close_state
                } else {
                    &self.paint.select_state
                };
                state.set(button.state());
                self.paint.paint();
            }
        }

        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.activate_rail_control(&window, self.id, button, self.close);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_and_press_dont_erase_selection_or_tint_disabled_controls() {
        let appearance = super::super::appearance::ChromeAppearance::default();
        for colors in [appearance.concept(), appearance.toggled().concept()] {
            let ordinary = RowPaint {
                colors,
                selected: false,
            };
            let selected = RowPaint {
                colors,
                selected: true,
            };

            for state in [ButtonState::HOVERED, ButtonState::PRESSED] {
                assert_eq!(ordinary.background(state, false), colors.hover);
                assert_eq!(ordinary.background(state, true), colors.titlebar);
                assert_eq!(selected.background(state, false), colors.toolbar);
                assert_eq!(selected.background(state, true), colors.border);
            }
            for state in [ButtonState::NORMAL, ButtonState::DISABLED] {
                for close in [false, true] {
                    assert_eq!(ordinary.background(state, close), colors.titlebar);
                    assert_eq!(selected.background(state, close), colors.toolbar);
                }
            }
        }
    }

    #[test]
    fn rounded_caps_leave_the_existing_full_hit_rect_and_gutter_intact() {
        assert_eq!(
            (WIDTH, ROW_WIDTH, ROW_HEIGHT, CLOSE_WIDTH),
            (168, 152, 32, 26)
        );
        let mut bottom = 0;
        for (top, height, inset) in ROUNDED_ROW {
            assert_eq!(top, bottom);
            assert!(inset >= 0 && 2 * inset < ROW_WIDTH);
            bottom += height;
        }
        assert_eq!(bottom, ROW_HEIGHT);
        assert_eq!(ROUNDED_ROW[0].2, ROUNDED_ROW[6].2);
        assert!(ROUNDED_ROW[0].2 > ROUNDED_ROW[1].2);
        assert_eq!(ROUNDED_ROW[3].2, 0);
        for (top, height, inset) in CLOSE_PILL {
            assert!(top >= 2 && top + height <= ROW_HEIGHT - 2);
            assert!(inset >= 0 && 2 * inset < CLOSE_WIDTH);
        }
    }

    #[test]
    fn the_local_mark_keeps_an_empty_gutter_and_readable_hollow_center() {
        assert!(!page_mark_pixel(2.0, 8.0));
        assert!(!page_mark_pixel(14.0, 8.0));
        assert!(page_mark_pixel(3.5, 8.0));
        assert!(page_mark_pixel(12.5, 8.0));
        assert!(!page_mark_pixel(8.0, 8.0));
    }

    #[test]
    fn rail_labels_reject_unsupplied_control_sequences() {
        assert_eq!(caption("Page\u{202e}\n"), "Page");
        assert_eq!(caption("\t"), "Untitled tab");
        assert_eq!(caption(&"x".repeat(50)).len(), 42);
    }
}
