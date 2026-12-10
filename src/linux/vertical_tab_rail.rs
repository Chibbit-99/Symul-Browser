//! The wide browser's left rail. These controls project the existing Chrome
//! tab identities; the adjacent deck continues to own the mounted browsers.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;

use super::{appearance::ConceptColors, tabs::Tabs};

pub(super) const WIDTH: i32 = 252;
const ROW_HEIGHT: i32 = 32;
const ROW_INSET: i32 = 8;
const ROW_WIDTH: i32 = WIDTH - 2 * ROW_INSET;
const CLOSE_WIDTH: i32 = 26;
// Reserve room for the separate footer even with six 32px rows, their
// gaps, and the wide toolbar. The real native bounds are checked at use.
const NEW_TAB_MIN_CLIENT_HEIGHT: i32 = 352;
const PAGE_MARK_EDGE: usize = 16;
const DARK_RAIL: u32 = 0xff1f_1f23;
const LIGHT_SELECTED_CENTER: u32 = 0xffe6_e8ec;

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
// One-pixel erosion of the outside silhouette. The remaining rim is
// continuous at the corners without borrowing space from the hit targets.
const CARD_CENTER: [(i32, i32, i32); 7] = [
    (1, 1, 5),
    (2, 1, 3),
    (3, 1, 2),
    (4, 24, 1),
    (28, 1, 2),
    (29, 1, 3),
    (30, 1, 5),
];
const CLOSE_PILL: [(i32, i32, i32); 3] = [(2, 2, 2), (4, 24, 0), (28, 2, 2)];

#[derive(Clone, Copy)]
struct RowPaint {
    colors: ConceptColors,
    selected: bool,
}

fn hot(state: ButtonState) -> bool {
    matches!(state, ButtonState::HOVERED | ButtonState::PRESSED)
}

impl RowPaint {
    fn center(self, state: ButtonState) -> u32 {
        if hot(state) {
            self.colors.hover
        } else if self.selected && self.colors.titlebar != DARK_RAIL {
            LIGHT_SELECTED_CENTER
        } else {
            self.colors.titlebar
        }
    }

    fn rim(self, state: ButtonState) -> u32 {
        if self.selected {
            self.colors.border
        } else {
            self.center(state)
        }
    }

    fn close_fill(self, state: ButtonState) -> u32 {
        if self.selected && hot(state) {
            self.colors.border
        } else {
            0
        }
    }

    fn close_text(self, state: ButtonState) -> u32 {
        if hot(state) {
            self.colors.text
        } else if self.colors.titlebar == DARK_RAIL {
            0xff9a_a0a6
        } else {
            0xff5f_6368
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
    rim: Plate,
    center: Plate,
    close_pill: Plate,
    current: Cell<Option<RowPaint>>,
    select_state: Cell<ButtonState>,
    close_state: Cell<ButtonState>,
    icon_key: Cell<Option<(u32, bool)>>,
}

impl RowChrome {
    fn new() -> Option<Self> {
        Some(Self {
            rim: Plate::new(0, ROW_WIDTH, &ROUNDED_ROW)?,
            center: Plate::new(0, ROW_WIDTH, &CARD_CENTER)?,
            close_pill: Plate::new(ROW_WIDTH - CLOSE_WIDTH, CLOSE_WIDTH, &CLOSE_PILL)?,
            current: Cell::new(None),
            select_state: Cell::new(ButtonState::NORMAL),
            close_state: Cell::new(ButtonState::DISABLED),
            icon_key: Cell::new(None),
        })
    }

    fn paint(&self) {
        let Some(style) = self.current.get() else {
            return;
        };
        let select = self.select_state.get();
        self.rim.fill(style.rim(select));
        self.center.fill(style.center(select));
        self.close_pill
            .fill(style.close_fill(self.close_state.get()));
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

#[derive(Clone)]
struct RailIcons {
    ordinary: Image,
    active: Image,
    disabled: Image,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FooterStamp {
    active: TabId,
    rail_epoch: u64,
    client: (i32, i32),
    enabled: bool,
}

struct Footer {
    spacer: Panel,
    button: LabelButton,
    stamp: FooterStamp,
    text_color: Rc<Cell<u32>>,
}

pub(super) struct Rail {
    panel: Panel,
    layout: BoxLayout,
    rows: RefCell<Vec<Row>>,
    footer: RefCell<Option<Footer>>,
    epoch: Cell<u64>,
    refresh: Cell<bool>,
    icons: RefCell<Option<(u32, RailIcons)>>,
    tabs: Weak<Tabs>,
}

impl Rail {
    pub(super) fn build(tabs: Weak<Tabs>) -> Option<Rc<Self>> {
        let mut delegate = RailSize::new();
        let panel = panel_create(Some(&mut delegate))?;
        let layout = panel.set_to_box_layout(Some(&BoxLayoutSettings {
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
            layout,
            rows: RefCell::new(Vec::new()),
            footer: RefCell::new(None),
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

    fn footer_stamp(&self, window: &Window, active: TabId, enabled: bool) -> Option<FooterStamp> {
        let client = window.client_area_bounds_in_screen();
        let rail_epoch = self.epoch.get();
        (self.panel.is_visible() != 0
            && client.width >= super::concept_titlebar::MIN_WIDTH
            && client.height >= NEW_TAB_MIN_CLIENT_HEIGHT
            && rail_epoch != u64::MAX)
            .then_some(FooterStamp {
                active,
                rail_epoch,
                client: (client.width, client.height),
                enabled,
            })
    }

    pub(super) fn new_tab_has_focus(&self) -> bool {
        self.footer.try_borrow().ok().is_some_and(|slot| {
            slot.as_ref()
                .is_some_and(|footer| footer.button.has_focus() != 0)
        })
    }

    pub(super) fn sync_new_tab(
        &self,
        window: &Window,
        active: Option<TabId>,
        enabled: bool,
        colors: ConceptColors,
    ) {
        let stamp = active.and_then(|id| self.footer_stamp(window, id, enabled));
        let current = self.footer.borrow().as_ref().and_then(|footer| {
            (Some(footer.stamp) == stamp)
                .then(|| (footer.button.clone(), footer.text_color.clone()))
        });
        if let Some((button, text_color)) = current {
            if text_color.replace(colors.text) != colors.text {
                button.set_enabled_text_colors(colors.text);
            }
            return;
        }
        let retired = self.footer.borrow_mut().take();
        let mut changed = retired.is_some();
        if let Some(footer) = retired {
            footer.button.set_enabled(0);
            self.panel
                .remove_child_view(Some(&mut View::from(&footer.button)));
            self.panel
                .remove_child_view(Some(&mut View::from(&footer.spacer)));
        }
        if let Some(stamp) = stamp {
            let text_color = Rc::new(Cell::new(colors.text));
            let mut delegate = RailNewTabButton::new(self.tabs.clone(), text_color.clone());
            let title = CefString::from("New tab");
            let mut spacer_delegate = TransparentRailControls::new();
            if let (Some(button), Some(spacer)) = (
                label_button_create(Some(&mut delegate), Some(&title)),
                panel_create(Some(&mut spacer_delegate)),
            ) {
                let hint = if enabled {
                    "New tab"
                } else {
                    "New tab, tab limit reached"
                };
                button.set_accessible_name(Some(&CefString::from(hint)));
                button.set_tooltip_text(Some(&CefString::from(hint)));
                button.set_font_list(Some(&CefString::from("Arial, 13px")));
                button.set_horizontal_alignment(HorizontalAlignment::CENTER);
                button.set_background_color(0);
                button.set_enabled_text_colors(colors.text);
                button.set_focusable(i32::from(enabled));
                button.set_enabled(i32::from(enabled));
                // The spacer also covers vacated row slots. Keep the rail
                // canvas visible on attach and after native theme changes.
                spacer.set_background_color(0);
                spacer.set_focusable(0);
                spacer.set_enabled(0);
                let mut spacer_view = View::from(&spacer);
                self.panel.add_child_view(Some(&mut spacer_view));
                self.layout.set_flex_for_view(Some(&mut spacer_view), 1);
                self.panel.add_child_view(Some(&mut View::from(&button)));
                self.footer.replace(Some(Footer {
                    spacer,
                    button,
                    stamp,
                    text_color,
                }));
                changed = true;
            }
        }
        if changed {
            window.layout();
        }
    }

    pub(super) fn owns_new_tab(&self, window: &Window, active: TabId, hit: &Button) -> bool {
        if hit.is_valid() == 0 {
            return false;
        }
        let Some(footer) = self.footer.try_borrow().ok().and_then(|slot| {
            slot.as_ref()
                .map(|footer| (footer.stamp, footer.button.clone()))
        }) else {
            return false;
        };
        let (stamp, button) = footer;
        if button.is_valid() == 0 || button.is_drawn() == 0 || button.is_enabled() == 0 {
            return false;
        }
        let owner = self
            .panel
            .window()
            .is_some_and(|owner| window.is_same(Some(&mut View::from(&owner))) != 0);
        let bounds = button.bounds_in_screen();
        let panel_bounds = self.panel.bounds_in_screen();
        let client = window.client_area_bounds_in_screen();
        contains_footer(&panel_bounds, &bounds)
            && contains_footer(&client, &bounds)
            && owner
            && self.footer_stamp(window, active, true) == Some(stamp)
            && hit.is_same(Some(&mut View::from(&button))) != 0
            && self.panel.is_drawn() != 0
            && self.rows.try_borrow().ok().is_some_and(|rows| {
                self.at_index(rows.len() as i32 + 1, &mut View::from(&button))
                    && rows.last().is_some_and(|row| {
                        let last = row.slot.bounds_in_screen();
                        last.y.saturating_add(last.height) <= bounds.y
                    })
            })
    }

    fn new_row(&self, id: TabId) -> Option<Row> {
        let paint = Rc::new(RowChrome::new()?);
        let mut slot_delegate = RailRowSlot::new(paint.clone());
        let slot = panel_create(Some(&mut slot_delegate))?;
        paint.rim.attach(&slot);
        paint.center.attach(&slot);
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
                retired.select.set_tooltip_text(Some(&CefString::from("")));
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
            let disclosed = disclosure_title(if attached { title } else { "" });
            let name = accessible_name(&disclosed, selected);
            let title_text = CefString::from(disclosed.as_str());
            // Chromium's clickable LabelButton has a native child label. Its
            // own tooltip can win over the button's on a text hover; put the
            // full bounded title in both and let native elision fit the row.
            row.select.set_text(Some(&title_text));
            if attached {
                row.select.set_tooltip_text(Some(&title_text));
            } else {
                row.select.set_tooltip_text(Some(&CefString::from("")));
            }
            let paint = RowPaint { colors, selected };
            row.paint.current.set(Some(paint));
            row.slot.set_background_color(colors.titlebar);
            let icon_key = (colors.text, selected);
            if row.paint.icon_key.get() != Some(icon_key)
                || row.select.image(ButtonState::NORMAL).is_none()
            {
                if let Some(icons) = &icons {
                    let mut mark = if selected {
                        icons.active.clone()
                    } else {
                        icons.ordinary.clone()
                    };
                    let mut disabled = icons.disabled.clone();
                    row.select.set_image(ButtonState::NORMAL, Some(&mut mark));
                    row.select
                        .set_image(ButtonState::DISABLED, Some(&mut disabled));
                    row.paint.icon_key.set(Some(icon_key));
                } else {
                    // A failed optional glyph must leave the real title legible.
                    row.select.set_image(ButtonState::NORMAL, None);
                    row.select.set_image(ButtonState::DISABLED, None);
                    row.paint.icon_key.set(None);
                }
            }
            row.select
                .set_accessible_name(Some(&CefString::from(name.as_str())));
            row.select.set_enabled_text_colors(colors.text);
            row.select.set_enabled(i32::from(attached));
            row.close
                .set_enabled_text_colors(paint.close_text(row.close.state()));
            row.close.set_enabled(i32::from(selected));
            row.close.set_visible(i32::from(selected));
            row.paint.select_state.set(row.select.state());
            row.paint.close_state.set(row.close.state());
            row.paint.paint();
        }
    }

    fn row_icons(&self, tone: u32) -> Option<RailIcons> {
        if let Some((current, icons)) = self.icons.borrow().as_ref()
            && *current == tone
        {
            return Some(icons.clone());
        }
        // One neutral local mark per palette and state, shared by every row.
        // Active contrast is independent of the deliberately quiet outline.
        let icons = RailIcons {
            ordinary: page_mark(tone, 128)?,
            active: page_mark(tone, 232)?,
            disabled: page_mark(tone, 89)?,
        };
        *self.icons.borrow_mut() = Some((tone, icons.clone()));
        Some(icons)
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

fn contains_footer(outer: &Rect, button: &Rect) -> bool {
    button.width == ROW_WIDTH
        && button.height == ROW_HEIGHT
        && button.x >= outer.x
        && button.y >= outer.y
        && button.x.saturating_add(button.width) <= outer.x.saturating_add(outer.width)
        && button.y.saturating_add(button.height) <= outer.y.saturating_add(outer.height)
}

fn page_mark_pixel(x: f32, y: f32) -> bool {
    // A small tab glyph, not a favicon, trust badge, or letter from page data.
    // Keep the same slot, title-bar stroke, and middle hollow, with softened corners.
    let rounded = |left: f32, top: f32, right: f32, bottom: f32, radius: f32| {
        if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
            return false;
        }
        let dx = x - x.clamp(left + radius, right - radius);
        let dy = y - y.clamp(top + radius, bottom - radius);
        dx * dx + dy * dy <= radius * radius
    };
    rounded(3.0, 3.0, 13.0, 13.0, 3.0) && !rounded(4.4, 5.3, 11.6, 11.6, 1.4)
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

fn disclosure_title(title: &str) -> String {
    let title: String = title
        .chars()
        .filter(|ch| {
            !ch.is_control()
                && !matches!(
                    ch,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(120)
        .collect();
    if title.trim().is_empty() {
        "Untitled tab".to_owned()
    } else {
        title
    }
}

fn accessible_name(disclosed: &str, selected: bool) -> String {
    if selected {
        format!("{disclosed}, selected tab")
    } else {
        format!("Switch to tab: {disclosed}")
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
                self.paint.rim.restore_bounds();
                self.paint.center.restore_bounds();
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
    struct RailNewTabButton {
        tabs: Weak<Tabs>,
        text_color: Rc<Cell<u32>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: ROW_WIDTH, height: ROW_HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(label) = view.and_then(|view| view.as_button())
                .and_then(|button| button.as_label_button())
            {
                label.set_background_color(0);
                label.set_enabled_text_colors(self.text_color.get());
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.request_rail_new_tab(&window, button);
            }
        }
    }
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
                    let text = if self.close {
                        paint.close_text(button.state())
                    } else {
                        paint.colors.text
                    };
                    label.set_enabled_text_colors(text);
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
                if self.close
                    && let (Some(label), Some(paint)) =
                        (button.as_label_button(), self.paint.current.get())
                {
                    label.set_enabled_text_colors(paint.close_text(state.get()));
                }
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
    fn the_outlined_selection_is_distinct_from_hover_and_preserves_the_rail() {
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
                assert_eq!(ordinary.center(state), colors.hover);
                assert_eq!(ordinary.rim(state), colors.hover);
                assert_eq!(ordinary.close_fill(state), 0);
                assert_eq!(selected.center(state), colors.hover);
                assert_eq!(selected.rim(state), colors.border);
                assert_eq!(selected.close_fill(state), colors.border);
                assert_eq!(selected.close_text(state), colors.text);
            }
            for state in [ButtonState::NORMAL, ButtonState::DISABLED] {
                assert_eq!(ordinary.center(state), colors.titlebar);
                assert_eq!(ordinary.rim(state), colors.titlebar);
                assert_eq!(selected.rim(state), colors.border);
                assert_eq!(selected.close_fill(state), 0);
                assert_ne!(selected.close_text(state), colors.text);
                if colors.titlebar == DARK_RAIL {
                    assert_eq!(selected.center(state), DARK_RAIL);
                    assert_eq!(selected.rim(state), 0xff3c_4043);
                } else {
                    assert_eq!(selected.center(state), LIGHT_SELECTED_CENTER);
                }
                assert_ne!(selected.center(state), colors.toolbar);
            }
        }
    }

    #[test]
    fn rounded_caps_leave_the_existing_full_hit_rect_and_gutter_intact() {
        assert_eq!(
            (WIDTH, ROW_WIDTH, ROW_HEIGHT, CLOSE_WIDTH),
            (252, 236, 32, 26)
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
        let coverage = |bands: &[(i32, i32, i32)], x, y| {
            bands.iter().any(|&(top, height, inset)| {
                y >= top && y < top + height && x >= inset && x < ROW_WIDTH - inset
            })
        };
        let outer = |x, y| coverage(&ROUNDED_ROW, x, y);
        for y in 0..ROW_HEIGHT {
            for x in 0..ROW_WIDTH {
                assert_eq!(
                    coverage(&CARD_CENTER, x, y),
                    outer(x, y)
                        && outer(x - 1, y)
                        && outer(x + 1, y)
                        && outer(x, y - 1)
                        && outer(x, y + 1)
                );
            }
        }
        for (top, height, inset) in CLOSE_PILL {
            assert!(top >= 2 && top + height <= ROW_HEIGHT - 2);
            assert!(inset >= 0 && 2 * inset < CLOSE_WIDTH);
        }
    }

    #[test]
    fn the_local_mark_softens_all_four_corners_without_moving_or_filling_it() {
        for (x, y) in [(3.5, 3.5), (12.5, 3.5), (3.5, 12.5), (12.5, 12.5)] {
            assert!(!page_mark_pixel(x, y));
        }
        assert!(!page_mark_pixel(2.0, 8.0));
        assert!(!page_mark_pixel(14.0, 8.0));
        assert!(page_mark_pixel(3.5, 8.0));
        assert!(page_mark_pixel(12.5, 8.0));
        assert!(page_mark_pixel(8.0, 3.5));
        assert!(page_mark_pixel(8.0, 12.5));
        assert!(!page_mark_pixel(8.0, 8.0));
    }

    #[test]
    fn rail_title_disclosure_strips_controls_and_keeps_the_bounded_suffix() {
        assert_eq!(disclosure_title("Page\u{202e}\n"), "Page");
        assert_eq!(disclosure_title(" \u{061c}\t\u{2069}"), "Untitled tab");
        let title = format!("{} tail", "界".repeat(42));
        let disclosed = disclosure_title(&title);
        assert_eq!(disclosed, title);
        assert!(disclosed.ends_with(" tail"));
        assert_eq!(
            accessible_name(&disclosed, true),
            format!("{title}, selected tab")
        );
        assert_eq!(
            accessible_name(&disclosed, false),
            format!("Switch to tab: {title}")
        );
        assert_eq!(disclosure_title(&"界".repeat(121)).chars().count(), 120);
    }
}
