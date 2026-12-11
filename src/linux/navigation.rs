//! Native controls for the visible Symul browser tab.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
#[cfg(test)]
use symul::launch;
use symul_chrome::{TabId, TabMove};
use symul_portable::calculator::{Calculation, MAX_INPUT_BYTES, calculate, claims_input};
use url::Url;

mod address_clip;
mod session_button;
mod toolbar_actions;

pub(super) use toolbar_actions::{
    Action as ToolbarAction, Binding as ToolbarActionBinding, Route as ToolbarActionRoute,
    install as install_toolbar_action, owns as owns_toolbar_action,
};

use super::{
    address_suggestions::Key as SuggestionKey,
    appearance::ConceptColors,
    concept_titlebar, tab_audio,
    tabs::{Cycle, TabSelection, Tabs},
};

pub(super) const ACTIVE_VIEW_ID: i32 = 101;
pub(super) const ADDRESS: i32 = 102;
const BACK: i32 = 103;
const FORWARD: i32 = 104;
const RELOAD: i32 = 105;
pub(super) const FOCUS_ADDRESS: i32 = 106;
const HOME: i32 = 107;
const TOOLBAR: i32 = 920;
const ADDRESS_SURROUND: i32 = 921;
const ADDRESS_CAPSULE: i32 = 1130;
const CONCEPT_RULE: i32 = 922;
const CONCEPT_NAV_OFFSET: i32 = 1_000;
const CONCEPT_TRAILING: i32 = 923;
const CONCEPT_TRAILING_WIDTH: i32 = 140;

const KEY_ENTER: i32 = 13;
const KEY_ESCAPE: i32 = 27;
const KEY_PAGE_UP: i32 = 33;
const KEY_PAGE_DOWN: i32 = 34;
const KEY_LEFT: i32 = 37;
const KEY_UP: i32 = 38;
const KEY_RIGHT: i32 = 39;
const KEY_DOWN: i32 = 40;
const KEY_ONE: i32 = 0x31;
const KEY_SIX: i32 = 0x36;
const KEY_NINE: i32 = 0x39;
const KEY_D: i32 = 68;
const KEY_L: i32 = 76;
const KEY_N: i32 = 78;
const KEY_R: i32 = 82;
const KEY_W: i32 = 87;
const KEY_F5: i32 = 116;
const KEY_F6: i32 = 117;
const MAX_ADDRESS_BYTES: usize = 16 * 1024;
const COMPACT_BELOW: i32 = 520;
const WIDE_BUTTON_WIDTH: i32 = 76;
const COMPACT_BUTTON_WIDTH: i32 = 38;
const CONCEPT_BUTTON_WIDTH: i32 = 32;
const CONCEPT_EDITOR_HEIGHT: i32 = 34;
const CONTROL_HEIGHT: i32 = 34;
const STATIC_BUTTONS: [(i32, &str, &str); 3] = [
    (BACK, "Back", "←"),
    (FORWARD, "Forward", "→"),
    (HOME, "Home", "⌂"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Density {
    Wide,
    Compact,
    Concept,
}

impl Density {
    fn for_width(width: i32) -> Self {
        if concept_titlebar::is_wide(width) {
            Self::Concept
        } else if (1..COMPACT_BELOW).contains(&width) {
            Self::Compact
        } else {
            Self::Wide
        }
    }

    fn for_window(window: &Window) -> Self {
        let width = window.client_area_bounds_in_screen().width;
        let density = Self::for_width(if width > 0 {
            width
        } else {
            window.size().width
        });
        if density == Self::Concept && !concept_titlebar::is_presented(window) {
            Self::Wide
        } else {
            density
        }
    }

    fn button_width(self) -> i32 {
        match self {
            Self::Wide => WIDE_BUTTON_WIDTH,
            Self::Compact => COMPACT_BUTTON_WIDTH,
            Self::Concept => CONCEPT_BUTTON_WIDTH,
        }
    }

    fn label<'a>(self, wide: &'a str, compact: &'a str) -> &'a str {
        match self {
            Self::Wide => wide,
            Self::Compact | Self::Concept => compact,
        }
    }
}

pub(super) fn toolbar(window: &Window, tabs: Weak<Tabs>, menu: &LabelButton) -> Option<Panel> {
    let outer = panel_create(None)?;
    outer.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 0,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    let mut toolbar_delegate = ToolbarSurface::new(tabs.clone());
    let toolbar = panel_create(Some(&mut toolbar_delegate))?;
    toolbar.set_id(TOOLBAR);
    let mut address_delegate = AddressEditor::new(tabs.clone(), Cell::new(false), Rc::default());
    let address = textfield_create(Some(&mut address_delegate))?;
    address.set_id(ADDRESS);
    address.set_accessible_name(Some(&CefString::from("Address")));
    address.set_placeholder_text(Some(&CefString::from("Enter a web address")));

    let row = toolbar.set_to_box_layout(Some(&toolbar_layout(false)))?;

    for (id, title) in [
        (BACK, "Back"),
        (FORWARD, "Forward"),
        (RELOAD, LoadAction::Reload.label()),
        (HOME, "Home"),
    ] {
        for concept in [false, true] {
            let mut delegate = NavigationButton::new(tabs.clone(), id, concept);
            let shown = if concept && id != RELOAD {
                STATIC_BUTTONS
                    .iter()
                    .find(|&&(button_id, _, _)| button_id == id)?
                    .2
            } else {
                title
            };
            let button = label_button_create(Some(&mut delegate), Some(&CefString::from(shown)))?;
            if concept {
                button.set_horizontal_alignment(HorizontalAlignment::CENTER);
                if id == RELOAD {
                    // Keep the native symbolic caption: the pressed control's
                    // actual Reload/Stop text is also its stale-intent guard.
                    button.set_font_list(Some(&CefString::from("Arial, 18px")));
                }
            }
            button.set_id(if concept { id + CONCEPT_NAV_OFFSET } else { id });
            set_button_name(&button, title);
            button.set_enabled(0);
            button.set_visible(i32::from(!concept));
            toolbar.add_child_view(Some(&mut View::from(&button)));
        }
    }
    let mut surround_delegate = ToolbarSurface::new(tabs.clone());
    let surround = panel_create(Some(&mut surround_delegate))?;
    surround.set_id(ADDRESS_SURROUND);
    let surround_layout = surround.set_to_box_layout(Some(&surround_layout(false)))?;
    // The clipped editor slot and eligible star have disjoint hit targets.
    // Only the editor's unused trailing edge can extend inside its own clip.
    let capsule = address_clip::capsule()?;
    capsule.set_id(ADDRESS_CAPSULE);
    let capsule_layout = capsule.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    let mut field = View::from(&address_clip::build(&address)?);
    capsule.add_child_view(Some(&mut field));
    capsule_layout.set_flex_for_view(Some(&mut field), 1);
    let mut capsule_view = View::from(&capsule);
    surround.add_child_view(Some(&mut capsule_view));
    surround_layout.set_flex_for_view(Some(&mut capsule_view), 1);
    let mut surround_view = View::from(&surround);
    toolbar.add_child_view(Some(&mut surround_view));
    row.set_flex_for_view(Some(&mut surround_view), 1);
    let mut trailing_delegate = ConceptTrailing::new();
    let trailing = panel_create(Some(&mut trailing_delegate))?;
    trailing.set_id(CONCEPT_TRAILING);
    trailing.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        main_axis_alignment: AxisAlignment::END,
        cross_axis_alignment: AxisAlignment::CENTER,
        between_child_spacing: 4,
        ..BoxLayoutSettings::default()
    }))?;
    if let Some(about) = session_button::build(tabs.clone()) {
        trailing.add_child_view(Some(&mut View::from(&about)));
    }
    trailing.add_child_view(Some(&mut View::from(menu)));
    trailing.set_visible(0);
    toolbar.add_child_view(Some(&mut View::from(&trailing)));
    outer.add_child_view(Some(&mut View::from(&toolbar)));
    let mut rule_delegate = ConceptRule::new();
    let rule = panel_create(Some(&mut rule_delegate))?;
    rule.set_id(CONCEPT_RULE);
    rule.set_visible(0);
    outer.add_child_view(Some(&mut View::from(&rule)));

    window.set_accelerator(FOCUS_ADDRESS, KEY_L, 0, 1, 0, 1);
    Some(outer)
}

pub(super) fn owns_about_toolbar(window: &Window, source: &Button) -> bool {
    session_button::owns(window, source)
}

pub(super) fn focus_about_toolbar(window: &Window) -> bool {
    session_button::focus(window)
}

pub(super) fn fits_about_toolbar(window: &Window) -> bool {
    Density::for_window(window) == Density::Concept
}

fn toolbar_layout(concept: bool) -> BoxLayoutSettings {
    BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: if concept { 4 } else { 6 },
        inside_border_insets: Insets {
            top: 6,
            left: 8,
            bottom: 6,
            right: 8,
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }
}

fn surround_layout(concept: bool) -> BoxLayoutSettings {
    BoxLayoutSettings {
        horizontal: 1,
        inside_border_insets: Insets {
            left: if concept { 12 } else { 0 },
            right: if concept { 6 } else { 0 },
            ..Insets::default()
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }
}

pub(super) fn paint_toolbar(window: &Window, colors: ConceptColors, concept: bool) {
    // The backing surfaces under the native editor follow the actual toolbar.
    for id in [TOOLBAR, ADDRESS_SURROUND] {
        if let Some(view) = window.view_for_id(id) {
            view.set_background_color(toolbar_fill(&view, colors, concept));
        }
    }
    for (id, color) in [
        (CONCEPT_TRAILING, if concept { colors.toolbar } else { 0 }),
        (CONCEPT_RULE, if concept { colors.border } else { 0 }),
    ] {
        if let Some(view) = window.view_for_id(id) {
            view.set_background_color(color);
        }
    }
    for id in [BACK, FORWARD, RELOAD, HOME] {
        if !concept {
            if let Some(button) = navigation_button(window, id) {
                paint_legacy_button(&button, colors, button.has_focus() != 0);
            }
            continue;
        }
        if let Some(button) = navigation_button(window, id + CONCEPT_NAV_OFFSET) {
            let palette_changed = button.background_color() != colors.toolbar;
            button.set_background_color(colors.toolbar);
            button.set_enabled_text_colors(colors.text);
            if let Some(glyph) = ToolbarGlyph::for_button(id)
                && (palette_changed || button.image(ButtonState::NORMAL).is_none())
            {
                glyph.apply(&button, colors.text);
            }
        }
    }
}

fn chrome_color(view: &View, id: sys::cef_color_id_t, fallback: u32) -> u32 {
    let value = view.theme_color(id as i32);
    if value >> 24 == 255 && value != 0xffff_0000 {
        value
    } else {
        fallback
    }
}

fn legacy_dark(colors: ConceptColors) -> bool {
    colors.toolbar == 0xff35_363a
}

fn toolbar_fill(view: &View, colors: ConceptColors, concept: bool) -> u32 {
    if concept || legacy_dark(colors) {
        colors.toolbar
    } else {
        // Keep the native compact Light surface distinct from the white
        // suggestion list below it. Wide concept chrome owns both palettes.
        chrome_color(
            view,
            sys::cef_color_id_t::CEF_ColorPrimaryBackground,
            0xfff6_f5f4,
        )
    }
}

fn paint_legacy_button(button: &LabelButton, colors: ConceptColors, focused: bool) {
    if !legacy_dark(colors) {
        use sys::cef_color_id_t as Color;
        let view = View::from(button);
        button.set_background_color(toolbar_fill(&view, colors, false));
        // Explicitly restore the native label colors after a switch from Dark.
        button.set_enabled_text_colors(chrome_color(
            &view,
            Color::CEF_ColorLabelForeground,
            0xff20_2124,
        ));
        button.set_text_color(
            ButtonState::DISABLED,
            chrome_color(&view, Color::CEF_ColorLabelForegroundDisabled, 0xff5f_6368),
        );
        return;
    }
    let (fill, ink) = if focused && button.is_enabled() != 0 {
        // A visible local keyboard-focus surface supplements, rather than
        // replaces, the native ring, which can be dark blue on a light host.
        (colors.accent, colors.badge_text)
    } else {
        (colors.toolbar, colors.text)
    };
    button.set_background_color(fill);
    button.set_enabled_text_colors(ink);
    button.set_text_color(ButtonState::DISABLED, 0xffb1_b5ba);
}

fn repaint_legacy(view: Option<&mut View>, tabs: &Weak<Tabs>, focused: Option<bool>) {
    let Some(tabs) = tabs.upgrade() else { return };
    let Some(button) = view
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    else {
        return;
    };
    let colors = tabs.work_picker_appearance().concept();
    paint_legacy_button(
        &button,
        colors,
        focused.unwrap_or_else(|| button.has_focus() != 0),
    );
}

// Independent simple strokes, drawn into the existing native LabelButtons.
// Match the concept's roughly 11×10 arrows and 14×14 home footprint without
// page assets, icon fonts, extra views, or a different input receiver.
#[derive(Clone, Copy)]
enum ToolbarGlyph {
    Back,
    Forward,
    Home,
}

type PointF = (f32, f32);
type Stroke = (PointF, PointF);

impl ToolbarGlyph {
    const EDGE: usize = 16;
    const OPACITY_DISABLED: u8 = 89;

    fn for_button(id: i32) -> Option<Self> {
        match id {
            BACK => Some(Self::Back),
            FORWARD => Some(Self::Forward),
            HOME => Some(Self::Home),
            _ => None,
        }
    }

    fn captions(self) -> (&'static str, &'static str) {
        match self {
            Self::Back => ("Back", "←"),
            Self::Forward => ("Forward", "→"),
            Self::Home => ("Home", "⌂"),
        }
    }

    fn raster(self, rgb: u32, opacity: u8, scale: usize) -> Vec<u8> {
        const ARROW: &[Stroke] = &[
            ((3.5, 8.0), (12.6, 8.0)),
            ((3.5, 8.0), (7.6, 4.1)),
            ((3.5, 8.0), (7.6, 11.9)),
        ];
        const HOME: &[Stroke] = &[
            ((2.0, 7.7), (8.0, 2.5)),
            ((8.0, 2.5), (14.0, 7.7)),
            ((3.5, 6.5), (3.5, 13.6)),
            ((3.5, 13.6), (12.5, 13.6)),
            ((12.5, 13.6), (12.5, 6.5)),
            ((6.6, 13.6), (6.6, 10.0)),
            ((6.6, 10.0), (9.4, 10.0)),
            ((9.4, 10.0), (9.4, 13.6)),
        ];
        let strokes = match self {
            Self::Back | Self::Forward => ARROW,
            Self::Home => HOME,
        };
        let [_, red, green, blue] = rgb.to_be_bytes();
        let edge = Self::EDGE * scale;
        let step = 1.0 / scale as f32;
        let mut pixels = Vec::with_capacity(edge * edge * 4);
        for y in 0..edge {
            for x in 0..edge {
                let mut covered = 0_u16;
                for sy in [0.125, 0.375, 0.625, 0.875] {
                    for sx in [0.125, 0.375, 0.625, 0.875] {
                        let px = (x as f32 + sx) * step;
                        let px = if matches!(self, Self::Forward) {
                            Self::EDGE as f32 - px
                        } else {
                            px
                        };
                        let py = (y as f32 + sy) * step;
                        if strokes.iter().any(|&stroke| on_stroke((px, py), stroke)) {
                            covered += 1;
                        }
                    }
                }
                let alpha = ((covered * u16::from(opacity) + 8) / 16) as u8;
                pixels.extend_from_slice(&[red, green, blue, alpha]);
            }
        }
        pixels
    }

    fn image(self, rgb: u32, opacity: u8) -> Option<Image> {
        let image = image_create()?;
        for scale in [1, 2] {
            let size = (Self::EDGE * scale) as i32;
            if image.add_bitmap(
                scale as f32,
                size,
                size,
                ColorType::RGBA_8888,
                AlphaType::POSTMULTIPLIED,
                Some(&self.raster(rgb, opacity, scale)),
            ) == 0
            {
                return None;
            }
        }
        Some(image)
    }

    fn apply(self, button: &LabelButton, rgb: u32) {
        let (name, fallback) = self.captions();
        if let (Some(mut normal), Some(mut disabled)) = (
            self.image(rgb, u8::MAX),
            self.image(rgb, Self::OPACITY_DISABLED),
        ) {
            button.set_image(ButtonState::NORMAL, Some(&mut normal));
            button.set_image(ButtonState::DISABLED, Some(&mut disabled));
            button.set_text(Some(&CefString::from("")));
        } else {
            // Never leave an actionable button blank or keep a stale palette
            // if either native image cannot be constructed.
            button.set_image(ButtonState::NORMAL, None);
            button.set_image(ButtonState::DISABLED, None);
            button.set_text(Some(&CefString::from(fallback)));
        }
        // Reapply the established accessible name after changing visible text.
        set_button_name(button, name);
    }
}

fn on_stroke((x, y): PointF, ((left, top), (right, bottom)): Stroke) -> bool {
    let (dx, dy) = (right - left, bottom - top);
    let progress = (((x - left) * dx + (y - top) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (rx, ry) = (x - (left + progress * dx), y - (top + progress * dy));
    rx * rx + ry * ry <= 0.82 * 0.82
}

wrap_panel_delegate! {
    struct ToolbarSurface {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let (Some(view), Some(tabs)) = (view, self.tabs.upgrade()) {
                let colors = tabs.work_picker_appearance().concept();
                let concept = view
                    .window()
                    .is_some_and(|window| concept_titlebar::is_presented(&window));
                view.set_background_color(toolbar_fill(view, colors, concept));
            }
        }
    }

    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct ConceptTrailing {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: CONCEPT_TRAILING_WIDTH, height: CONCEPT_BUTTON_WIDTH }
        }
    }

    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct ConceptRule {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1, height: 1 }
        }
    }

    impl PanelDelegate {}
}

/// Reflow the existing controls without replacing the address field or
/// refreshing its text. The same CEF views retain their focus and commands.
pub(super) fn window_resized(window: &Window) {
    let density = Density::for_window(window);
    let Some(back) = navigation_button(window, BACK) else {
        return;
    };
    let expected_back = density.label(STATIC_BUTTONS[0].1, STATIC_BUTTONS[0].2);
    let concept = density == Density::Concept;
    let Some(rule) = window.view_for_id(CONCEPT_RULE) else {
        return;
    };
    let mode_changed = (rule.is_visible() != 0) != concept;
    if !mode_changed && CefString::from(&back.text()).to_string() == expected_back {
        return;
    }
    if mode_changed {
        let (Some(toolbar), Some(surround), Some(mut capsule), Some(editor), Some(trailing)) = (
            window.view_for_id(TOOLBAR).and_then(|view| view.as_panel()),
            window
                .view_for_id(ADDRESS_SURROUND)
                .and_then(|view| view.as_panel()),
            window.view_for_id(ADDRESS_CAPSULE),
            window.view_for_id(ADDRESS),
            window.view_for_id(CONCEPT_TRAILING),
        ) else {
            return;
        };
        let (Some(row), Some(field)) = (
            toolbar.set_to_box_layout(Some(&toolbar_layout(concept))),
            surround.set_to_box_layout(Some(&surround_layout(concept))),
        ) else {
            return;
        };
        row.set_flex_for_view(Some(&mut View::from(&surround)), 1);
        field.set_flex_for_view(Some(&mut capsule), 1);
        // The same editor uses a concept-only height. Clear its cached
        // preference on a mode change, without replacing its text or focus.
        editor.invalidate_layout();
        for id in [BACK, FORWARD, RELOAD, HOME] {
            if let Some(legacy) = navigation_button(window, id) {
                legacy.set_visible(i32::from(!concept));
            }
            if let Some(wide) = navigation_button(window, id + CONCEPT_NAV_OFFSET) {
                wide.set_visible(i32::from(concept));
            }
        }
        if !concept {
            toolbar_actions::hide_outside_concept(window);
        }
        trailing.set_visible(i32::from(concept));
        rule.set_visible(i32::from(concept));
    }
    for (id, wide, compact) in STATIC_BUTTONS {
        if let Some(button) = navigation_button(window, id) {
            button.set_text(Some(&CefString::from(density.label(wide, compact))));
            button.invalidate_layout();
        }
    }
    if let Some(button) = navigation_button(window, RELOAD) {
        // Reproject the last shown intent, not current CEF load state. A
        // delayed click must not interpret an old Stop as a fresh Reload.
        let shown = CefString::from(&button.text()).to_string();
        if let Some(action) = LoadAction::from_label(&shown) {
            present_load_button(&button, action, density);
        }
        button.invalidate_layout();
    }
    for id in [BACK, FORWARD, RELOAD, HOME] {
        if let Some(wide) = navigation_button(window, id + CONCEPT_NAV_OFFSET) {
            wide.invalidate_layout();
        }
    }
    if let Some(toolbar) = back.parent_view() {
        toolbar.invalidate_layout();
    }
    window.layout();
    address_clip::sync(window);
}

pub(super) fn synchronize(window: &Window) {
    let Some(field) = address_field(window) else {
        return;
    };
    if let Some(browser) = active_browser(window) {
        sync_address(&field, &browser);
        sync_buttons(
            window,
            browser.can_go_back(),
            browser.can_go_forward(),
            Some(browser.is_loading() != 0),
        );
    } else {
        set_address(&field, "");
        sync_buttons(window, 0, 0, None);
    }
}

pub(super) fn focus_address(window: &Window) -> bool {
    let Some(field) = address_field(window) else {
        return false;
    };
    field.request_focus();
    field.select_all(0);
    true
}

// The page-only Alt+D and F6 paths must not reuse the global Ctrl+L handler:
// that handler closes native overlays and can run outside a focused page.
fn focus_address_from_page(
    tabs: &Tabs,
    id: TabId,
    window: &Window,
    browser: &Browser,
    active: &Browser,
) -> bool {
    let Some((owner, browser_id)) = tabs.normal_window_source() else {
        return false;
    };
    let mut current_window = View::from(window);
    let mut current_browser = active.clone();
    if browser_id != browser.identifier()
        || owner.is_same(Some(&mut current_window)) == 0
        || browser.is_same(Some(&mut current_browser)) == 0
        || !tabs.is_active(id)
    {
        return false;
    }
    let Some(page) = window
        .view_for_id(ACTIVE_VIEW_ID)
        .and_then(|view| view.as_browser_view())
    else {
        return false;
    };
    if page.is_drawn() == 0 || page.has_focus() == 0 {
        return false;
    }
    let Some(field) = address_field(window) else {
        return false;
    };
    if field.is_valid() == 0
        || field.is_attached() == 0
        || field.is_drawn() == 0
        || field.is_enabled() == 0
        || field.is_focusable() == 0
        || field.has_focus() != 0
        || !field
            .window()
            .is_some_and(|field_owner| field_owner.is_same(Some(&mut current_window)) != 0)
    {
        return false;
    }
    field.request_focus();
    if window.is_active() == 0 || field.is_valid() == 0 || field.has_focus() == 0 {
        return false;
    }
    field.select_all(0);
    true
}

pub(super) fn address_changed(
    browser: Option<&mut Browser>,
    frame: Option<&mut Frame>,
    url: Option<&CefString>,
) {
    if !frame.is_some_and(|frame| frame.is_main() != 0) {
        return;
    }
    let Some(window) = window_for_browser(browser) else {
        return;
    };
    let Some(field) = address_field(&window) else {
        return;
    };
    if field.has_focus() == 0 {
        let url = url.map(ToString::to_string).unwrap_or_default();
        set_address(&field, &visible_address(&url));
    }
}

pub(super) fn loading_changed(browser: Option<&mut Browser>, can_back: i32, can_forward: i32) {
    let Some(browser) = browser else {
        return;
    };
    let id = browser.identifier();
    let Some(window) = window_for_browser(Some(browser)) else {
        return;
    };
    let Some(active) = active_browser(&window).filter(|active| active.identifier() == id) else {
        return;
    };
    let loading = active.is_loading() != 0;
    sync_buttons(&window, can_back, can_forward, Some(loading));
}

pub(super) fn window_for_browser(browser: Option<&mut Browser>) -> Option<Window> {
    browser_view_get_for_browser(browser)?.window()
}

fn address_field(window: &Window) -> Option<Textfield> {
    window.view_for_id(ADDRESS)?.as_textfield()
}

/// The address field's current text, typed or displayed.
pub(super) fn address_text(window: &Window) -> Option<String> {
    address_field(window).map(|field| field_text(&field))
}

fn field_text(field: &Textfield) -> String {
    CefString::from(&field.text()).to_string()
}

// The Userfree value owns the native allocation. A borrowed CEF string
// wrapper keeps the span scoped to this call: no extra whole-field copy,
// raw pointer dereference in Symul, or UTF-8 conversion of oversized input.
fn with_address_units<T>(field: &Textfield, read: impl FnOnce(&[u16]) -> T) -> T {
    let native = field.text();
    let raw: Option<&cef::sys::_cef_string_utf16_t> = (&native).into();
    let borrowed = raw.map(|value| {
        CefString::from(cef::sys::_cef_string_utf16_t {
            str_: value.str_,
            length: value.length,
            dtor: None,
        })
    });
    read(
        borrowed
            .as_ref()
            .and_then(CefString::as_slice)
            .unwrap_or_default(),
    )
}

fn calculator_claims_units(units: &[u16]) -> bool {
    units.first().is_some_and(|&unit| {
        u8::try_from(unit).is_ok_and(|byte| std::str::from_utf8(&[byte]).is_ok_and(claims_input))
    })
}

pub(super) fn calculator_address_claimed(window: &Window) -> bool {
    address_field(window).is_some_and(|field| with_address_units(&field, calculator_claims_units))
}

fn suggestion_baseline(field: &Textfield) -> String {
    if with_address_units(field, calculator_claims_units) {
        String::new()
    } else {
        field_text(field)
    }
}

#[derive(PartialEq, Eq)]
enum CalculatorDraft {
    Bounded(Vec<u16>),
    Oversized,
}

impl CalculatorDraft {
    fn capture(units: &[u16]) -> Option<Self> {
        if !calculator_claims_units(units) {
            return None;
        }
        Some(if units.len() <= MAX_INPUT_BYTES {
            Self::Bounded(units.to_vec())
        } else {
            Self::Oversized
        })
    }

    fn calculate(&self) -> Calculation {
        let Self::Bounded(units) = self else {
            return Calculation::Invalid;
        };
        // The portable grammar is ASCII. Reject non-ASCII before creating a
        // String so the one transient conversion stays within the byte cap.
        if units.iter().any(|&unit| unit > 0x7f) {
            return Calculation::Invalid;
        }
        String::from_utf16(units).map_or(Calculation::Invalid, |text| calculate(&text))
    }
}

fn owns_address_field(tabs: &Tabs, window: &Window, field: &Textfield) -> bool {
    if field.is_valid() == 0
        || field.is_attached() == 0
        || field.is_drawn() == 0
        || field.has_focus() == 0
    {
        return false;
    }
    let Some((owned, _)) = tabs.normal_window_source() else {
        return false;
    };
    let mut owned_view = View::from(&owned);
    let mut actual_field = View::from(field);
    window.is_same(Some(&mut owned_view)) != 0
        && window
            .view_for_id(ADDRESS)
            .is_some_and(|registered| registered.is_same(Some(&mut actual_field)) != 0)
}

/// Vertical arrows step through visible suggestions. A plain physical
/// horizontal arrow drops the highlight without claiming the caret key.
fn suggestion_key(event: &KeyEvent) -> Option<SuggestionKey> {
    const MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
    match event.windows_key_code {
        KEY_DOWN if event.modifiers & MODIFIERS == 0 => Some(SuggestionKey::Down),
        KEY_UP if event.modifiers & MODIFIERS == 0 => Some(SuggestionKey::Up),
        KEY_LEFT | KEY_RIGHT
            if event.type_ == KeyEventType::RAWKEYDOWN
                && event.is_system_key == 0
                && event.modifiers & (MODIFIERS | EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0) == 0 =>
        {
            Some(SuggestionKey::ClearHighlight)
        }
        KEY_ENTER => Some(SuggestionKey::Enter),
        KEY_ESCAPE => Some(SuggestionKey::Escape),
        _ => None,
    }
}

// The pinned Views Textfield converts a native physical non-character
// KeyPressed to RAWKEYDOWN, carries Alt as a system key, and preserves repeat.
// Reserve the whole Alt+Return family so rejected variants cannot fall through
// to the ordinary Enter behavior and navigate the source document.
fn address_new_tab_key(event: &KeyEvent) -> Option<bool> {
    const ALT: u32 = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0;
    const ALT_GR: u32 = EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
    const BINDING_FLAGS: u32 = ALT
        | ALT_GR
        | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0
        | EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0;
    if event.windows_key_code != KEY_ENTER || event.modifiers & (ALT | ALT_GR) == 0 {
        return None;
    }
    Some(
        event.type_ == KeyEventType::RAWKEYDOWN
            && event.is_system_key != 0
            && event.modifiers & BINDING_FLAGS == ALT,
    )
}

fn open_typed_address_in_new_tab(tabs: &Rc<Tabs>, window: &Window, field: &Textfield) {
    if field.is_valid() == 0
        || field.is_attached() == 0
        || field.is_drawn() == 0
        || field.has_focus() == 0
    {
        return;
    }
    let Some((owner_window, owner_browser)) = tabs.normal_window_source() else {
        return;
    };
    let mut owner = View::from(&owner_window);
    let mut exact_field = View::from(field);
    if window.is_same(Some(&mut owner)) == 0
        || !window
            .view_for_id(ADDRESS)
            .is_some_and(|view| view.is_same(Some(&mut exact_field)) != 0)
    {
        return;
    }
    let Some(browser) = content_view(window).and_then(|view| view.browser()) else {
        return;
    };
    if browser.identifier() != owner_browser {
        return;
    }
    let draft = field_text(field);
    let Some(target) = input_destination(&draft) else {
        return;
    };
    if displayed_address(&browser) == target.as_str() {
        return;
    }
    // Same exact owned-window tab factory as the native link action. It
    // reserves before attaching CEF and refuses the cap. Never load a frame
    // or fall back to navigating the source on rejection.
    tabs.open_link_menu_target(window, target.as_str());
}

fn content_view(window: &Window) -> Option<BrowserView> {
    window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()
}

fn navigation_button(window: &Window, id: i32) -> Option<LabelButton> {
    window.view_for_id(id)?.as_button()?.as_label_button()
}

fn toolbar_cycle_key(kind: KeyEventType, key: i32, flags: u32, system: i32) -> Option<Cycle> {
    const CTRL: u32 = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
    const ALLOWED: u32 = CTRL
        | EventFlags::CEF_EVENTFLAG_CAPS_LOCK_ON.0
        | EventFlags::CEF_EVENTFLAG_NUM_LOCK_ON.0
        | EventFlags::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
    let exact_control = flags & CTRL != 0 && flags & !ALLOWED == 0;
    if kind != KeyEventType::RAWKEYDOWN || system != 0 || !exact_control {
        return None;
    }
    match key {
        KEY_PAGE_UP => Some(Cycle::Backward),
        KEY_PAGE_DOWN => Some(Cycle::Forward),
        _ => None,
    }
}

pub(super) fn toolbar_tab_cycle(window: &Window, event: &KeyboardInputEvent) -> Option<Cycle> {
    let direction = toolbar_cycle_key(
        event.type_,
        event.windows_key_code,
        event.modifiers,
        event.is_system_key,
    )?;
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || window.is_active() == 0
    {
        return None;
    }
    let mut focused = window.focused_view()?;
    let id = focused.id();
    let offset = if concept_titlebar::is_presented(window) {
        CONCEPT_NAV_OFFSET
    } else {
        0
    };
    if !matches!(id.checked_sub(offset)?, BACK | FORWARD | RELOAD | HOME) {
        return None;
    }
    let mut toolbar = window.view_for_id(TOOLBAR)?;
    let button = navigation_button(window, id)?;
    let parent = button.parent_view()?;
    let mut actual_window = View::from(window);
    (toolbar.is_drawn() != 0
        && button.is_valid() != 0
        && button.is_attached() != 0
        && button.is_drawn() != 0
        && button.is_enabled() != 0
        && button.has_focus() != 0
        && button.is_same(Some(&mut focused)) != 0
        && parent.is_same(Some(&mut toolbar)) != 0
        && button.window()?.is_same(Some(&mut actual_window)) != 0)
        .then_some(direction)
}

fn set_button_name(button: &LabelButton, name: &str) {
    let name = CefString::from(name);
    button.set_accessible_name(Some(&name));
    button.set_tooltip_text(Some(&name));
}

fn active_browser(window: &Window) -> Option<Browser> {
    content_view(window)?
        .browser()
        .filter(|browser| browser.is_valid() != 0)
}

fn sync_buttons(window: &Window, can_back: i32, can_forward: i32, loading: Option<bool>) {
    for (id, enabled) in [
        (BACK, can_back),
        (FORWARD, can_forward),
        (HOME, i32::from(loading.is_some())),
    ] {
        for offset in [0, CONCEPT_NAV_OFFSET] {
            if let Some(button) = window.view_for_id(id + offset) {
                button.set_enabled(enabled);
            }
        }
    }
    for offset in [0, CONCEPT_NAV_OFFSET] {
        if let Some(button) = navigation_button(window, RELOAD + offset) {
            let action = LoadAction::for_loading(loading.unwrap_or(false));
            let density = if offset == 0 {
                Density::for_window(window)
            } else {
                Density::Concept
            };
            present_load_button(&button, action, density);
            button.set_enabled(i32::from(loading.is_some()));
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoadAction {
    Reload,
    Stop,
}

impl LoadAction {
    fn for_loading(is_loading: bool) -> Self {
        if is_loading {
            return Self::Stop;
        }
        Self::Reload
    }

    fn label(self) -> &'static str {
        match self {
            Self::Reload => "Reload",
            Self::Stop => "Stop",
        }
    }

    fn visual(self, density: Density) -> &'static str {
        let symbol = match self {
            Self::Reload => "↻",
            Self::Stop => "×",
        };
        density.label(self.label(), symbol)
    }

    fn from_label(shown: &str) -> Option<Self> {
        [Self::Reload, Self::Stop].into_iter().find(|action| {
            action.visual(Density::Wide) == shown || action.visual(Density::Compact) == shown
        })
    }

    fn for_press(is_loading: bool, shown: &str) -> Option<Self> {
        let current = Self::for_loading(is_loading);
        // If CEF changed state since the label was presented, refresh the label
        // instead of interpreting a stale Stop click as an unexpected Reload.
        (Self::from_label(shown) == Some(current)).then_some(current)
    }
}

fn present_load_button(button: &LabelButton, action: LoadAction, density: Density) {
    let shown = CefString::from(&button.text()).to_string();
    if shown != action.visual(density) {
        button.set_text(Some(&CefString::from(action.visual(density))));
        set_button_name(button, action.label());
    }
}

fn press_load_button(button: &Button, browser: &Browser, density: Density) -> bool {
    let Some(label) = button.as_label_button() else {
        return false;
    };
    let loading = browser.is_loading() != 0;
    let shown = CefString::from(&label.text()).to_string();
    match LoadAction::for_press(loading, &shown) {
        Some(LoadAction::Reload) => browser.reload(),
        Some(LoadAction::Stop) => browser.stop_load(),
        None => {
            let current = LoadAction::for_loading(loading);
            present_load_button(&label, current, density);
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PageNavigation {
    Back,
    Forward,
    Home,
}

impl PageNavigation {
    fn run(self, browser: &Browser) -> bool {
        match self {
            Self::Back if browser.can_go_back() != 0 => browser.go_back(),
            Self::Forward if browser.can_go_forward() != 0 => browser.go_forward(),
            _ => return false,
        }
        true
    }
}

/// Home is an immediate gesture in the current owned browser, not a launch
/// target. Don't keep a native borrow or queue a load after the owner check.
fn run_home(tabs: &Weak<Tabs>, window: &Window, browser: &Browser) -> bool {
    let Some(tabs) = tabs.upgrade() else {
        return false;
    };
    let Some(frame) = browser.main_frame().filter(|frame| frame.is_valid() != 0) else {
        return false;
    };
    let current = CefString::from(&frame.url()).to_string();
    let Some(destination) = tabs.owned_home_destination(window, browser.identifier()) else {
        return false;
    };
    if current != destination {
        frame.load_url(Some(&CefString::from(destination.as_str())));
    }
    true
}

#[derive(Debug, Eq, PartialEq)]
enum Shortcut {
    Run(PageNavigation),
    FocusAddress,
    NewNormalWindow,
    CloseNormalWindow,
    Reload,
    ToggleAudio,
    MoveTab(TabMove),
    SelectTab(TabSelection),
    IgnoreRepeat,
}

fn page_shortcut(event: &KeyboardInputEvent, editable: bool) -> Option<Shortcut> {
    if let Some(audio) = tab_audio::shortcut(event, editable) {
        return Some(match audio {
            tab_audio::AudioKey::Toggle => Shortcut::ToggleAudio,
            tab_audio::AudioKey::IgnoreRepeat => Shortcut::IgnoreRepeat,
        });
    }

    const ALT: u32 = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0;
    const CTRL: u32 = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
    const CTRL_SHIFT: u32 = CTRL | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0;
    const KEYBOARD_MODIFIERS: u32 = ALT
        | CTRL_SHIFT
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
    const CLOSE_EVENT_FLAGS: u32 = CTRL_SHIFT
        | EventFlags::CEF_EVENTFLAG_CAPS_LOCK_ON.0
        | EventFlags::CEF_EVENTFLAG_NUM_LOCK_ON.0
        | EventFlags::CEF_EVENTFLAG_SCROLL_LOCK_ON.0
        | EventFlags::CEF_EVENTFLAG_IS_LEFT.0
        | EventFlags::CEF_EVENTFLAG_IS_RIGHT.0
        | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;

    // BrowserView input arrives as RAWKEYDOWN. Leave char and release events
    // alone; accepting both keydown presentations could route one key twice.
    if editable || event.type_ != KeyEventType::RAWKEYDOWN {
        return None;
    }

    let not_keypad = event.modifiers & EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0 == 0;
    let ordinary_key = event.is_system_key == 0 && not_keypad;
    // Chromium uses Windows-equivalent key codes on Linux. A matching Alt
    // chord can legitimately be classified as a system key.
    let action = match (event.modifiers & KEYBOARD_MODIFIERS, event.windows_key_code) {
        (ALT, 37) => Shortcut::Run(PageNavigation::Back),
        (ALT, 39) => Shortcut::Run(PageNavigation::Forward),
        (ALT, 36) => Shortcut::Run(PageNavigation::Home),
        (ALT, KEY_D) if event.is_system_key != 0 && not_keypad => Shortcut::FocusAddress,
        (0, KEY_F6) if ordinary_key => Shortcut::FocusAddress,
        (CTRL, KEY_N)
            if ordinary_key && event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 == 0 =>
        {
            Shortcut::NewNormalWindow
        }
        (CTRL_SHIFT, KEY_W) if ordinary_key && event.modifiers & !CLOSE_EVENT_FLAGS == 0 => {
            Shortcut::CloseNormalWindow
        }
        (CTRL, KEY_R) | (0, KEY_F5) if ordinary_key => Shortcut::Reload,
        (CTRL, KEY_PAGE_UP) if ordinary_key => {
            Shortcut::SelectTab(TabSelection::Relative(Cycle::Backward))
        }
        (CTRL, KEY_PAGE_DOWN) if ordinary_key => {
            Shortcut::SelectTab(TabSelection::Relative(Cycle::Forward))
        }
        (CTRL_SHIFT, KEY_PAGE_UP) => Shortcut::MoveTab(TabMove::Earlier),
        (CTRL_SHIFT, KEY_PAGE_DOWN) => Shortcut::MoveTab(TabMove::Later),
        (CTRL, key @ KEY_ONE..=KEY_SIX) => {
            Shortcut::SelectTab(TabSelection::Ordinal(usize::try_from(key - KEY_ONE).ok()?))
        }
        (CTRL, KEY_NINE) if ordinary_key => Shortcut::SelectTab(TabSelection::Last),
        _ => return None,
    };
    Some(
        if event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 == 0 {
            action
        } else {
            Shortcut::IgnoreRepeat
        },
    )
}

pub(super) fn shortcut_handler(tabs: Weak<Tabs>, id: TabId) -> InputHandler {
    PageInput::new(tabs, id)
}

wrap_input_handler! {
    struct PageInput {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl InputHandler {
        fn on_pre_keyboard_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyboardInputEvent>,
            context: Option<&InputEventContext>,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let (Some(browser), Some(event), Some(context)) = (browser, event, context) else {
                return 0;
            };
            #[cfg(test)]
            if super::window_fullscreen_fixture::page_key(browser, event, context.focus_on_editable_field != 0) {
                return 1;
            }
            let Some(shortcut) = page_shortcut(event, context.focus_on_editable_field != 0) else {
                return 0;
            };
            let identifier = browser.identifier();
            let Some(window) = window_for_browser(Some(browser)) else {
                return 0;
            };
            let Some(active) = active_browser(&window).filter(|tab| tab.identifier() == identifier)
            else {
                return 0;
            };
            match shortcut {
                Shortcut::Run(PageNavigation::Home) => {
                    run_home(&self.tabs, &window, &active);
                }
                Shortcut::Run(navigation) => {
                    navigation.run(&active);
                }
                Shortcut::FocusAddress => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    if !focus_address_from_page(&tabs, self.id, &window, browser, &active) {
                        return 0;
                    }
                }
                Shortcut::NewNormalWindow => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    let mut current_browser = active.clone();
                    if browser.is_same(Some(&mut current_browser)) == 0
                        || !tabs.request_normal_window_from_page(&window, self.id, identifier)
                    {
                        return 0;
                    }
                }
                Shortcut::CloseNormalWindow => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    let mut current_browser = active.clone();
                    // The CEF browser process handles this before renderer dispatch.
                    // Page-created DOM events never enter this route. On Linux the
                    // CEF OS-event handle does not attest physical input provenance.
                    if browser.is_same(Some(&mut current_browser)) == 0
                        || !tabs.request_normal_window_close_from_page(&window, self.id, identifier)
                    {
                        return 0;
                    }
                }
                Shortcut::Reload => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    let Some((actual, owner_browser)) = tabs.normal_window_source() else {
                        return 0;
                    };
                    let mut current_window = View::from(&window);
                    let mut current_browser = active.clone();
                    if owner_browser != identifier
                        || actual.is_same(Some(&mut current_window)) == 0
                        || browser.is_same(Some(&mut current_browser)) == 0
                        || !tabs.is_active(self.id)
                    {
                        return 0;
                    }
                    // This gesture is only Reload, never Stop or a typed load.
                    // CEF owns the regular reload and any repost confirmation.
                    if active.is_loading() == 0 && active.has_document() != 0 {
                        active.reload();
                    }
                }
                Shortcut::ToggleAudio => {
                    let Some(tabs) = self.tabs.upgrade().filter(|tabs| tabs.is_active(self.id))
                    else {
                        return 0;
                    };
                    if tab_audio::toggle(&active).is_some() {
                        tabs.refresh_tab_audio(&window);
                    }
                }
                Shortcut::MoveTab(direction) => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    let _ = tabs.move_active_tab(&window, self.id, direction);
                }
                Shortcut::SelectTab(selection) => {
                    let Some(tabs) = self.tabs.upgrade() else { return 0 };
                    tabs.select_tab(&window, self.id, selection);
                }
                Shortcut::IgnoreRepeat => {}
            }
            // Consume a recognized chord in the active page even if that
            // direction is unavailable or the key is held. No native text
            // control is routed through this BrowserView input handler.
            1
        }
    }
}

fn set_address(field: &Textfield, url: &str) {
    field.set_text(Some(&CefString::from(url)));
}

fn sync_address(field: &Textfield, browser: &Browser) {
    set_address(field, &displayed_address(browser));
}

/// The main frame's current address as the address field would display it.
/// Blank, Start and unsupported pages have none.
pub(super) fn displayed_address(browser: &Browser) -> String {
    let address = browser
        .main_frame()
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default();
    visible_address(&address)
}

fn supported_url(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn visible_address(text: &str) -> String {
    supported_url(text).map_or_else(String::new, |url| url.to_string())
}

fn input_destination(input: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty()
        || claims_input(input)
        || input.len() > MAX_ADDRESS_BYTES
        || input.chars().any(char::is_whitespace)
        || input.chars().any(char::is_control)
    {
        return None;
    }
    if input.contains("://") {
        return supported_url(input);
    }
    if input.starts_with(['/', '#', '?', '\\']) {
        return None;
    }
    let url = supported_url(&format!("https://{input}"))?;
    let host = url.host_str()?;
    (host.eq_ignore_ascii_case("localhost") || host.contains('.') || host.starts_with('['))
        .then_some(url)
}

wrap_button_delegate! {
    struct NavigationButton {
        tabs: Weak<Tabs>,
        id: i32,
        concept: bool,
    }

    impl ViewDelegate {
        fn preferred_size(&self, view: Option<&mut View>) -> Size {
            let density = if self.concept {
                Density::Concept
            } else {
                view.and_then(|view| view.window())
                    .as_ref()
                    .map_or(Density::Wide, Density::for_window)
            };
            Size { width: density.button_width(), height: CONTROL_HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if !self.concept {
                repaint_legacy(view, &self.tabs, None);
            }
        }

        fn on_focus(&self, view: Option<&mut View>) {
            if !self.concept {
                repaint_legacy(view, &self.tabs, Some(true));
            }
        }

        fn on_blur(&self, view: Option<&mut View>) {
            if !self.concept {
                repaint_legacy(view, &self.tabs, Some(false));
            }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            let Some(window) = button.window() else { return };
            if button.is_drawn() == 0 || self.concept != concept_titlebar::is_presented(&window) {
                return;
            }
            let Some(webview) = content_view(&window) else { return };
            let Some(browser) = webview.browser() else { return };
            if browser.is_valid() == 0 {
                return;
            }
            let handled = match self.id {
                BACK => PageNavigation::Back.run(&browser),
                FORWARD => PageNavigation::Forward.run(&browser),
                RELOAD => press_load_button(button, &browser, Density::for_window(&window)),
                HOME => run_home(&self.tabs, &window, &browser),
                _ => false,
            };
            if !handled {
                return;
            }
            webview.request_focus();
        }
    }
}

wrap_textfield_delegate! {
    struct AddressEditor {
        tabs: Weak<Tabs>,
        draft_edited: Cell<bool>,
        last_calculator: Rc<RefCell<Option<CalculatorDraft>>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, view: Option<&mut View>) -> Size {
            if view
                .and_then(|view| view.window())
                .as_ref()
                .is_some_and(|window| Density::for_window(window) == Density::Concept)
            {
                Size { width: 120, height: CONCEPT_EDITOR_HEIGHT }
            } else {
                // Let CEF compute the existing native compact editor size.
                Size::default()
            }
        }

        fn on_focus(&self, view: Option<&mut View>) {
            self.draft_edited.set(false);
            *self.last_calculator.borrow_mut() = None;
            let Some(field) = view.and_then(|view| view.as_textfield()) else { return };
            let Some(window) = field.window() else { return };
            toolbar_actions::address_focus_changed(&window);
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.address_focused(&window, &suggestion_baseline(&field));
            }
        }

        fn on_blur(&self, view: Option<&mut View>) {
            self.draft_edited.set(false);
            *self.last_calculator.borrow_mut() = None;
            let Some(field) = view.and_then(|view| view.as_textfield()) else { return };
            let Some(window) = field.window() else { return };
            toolbar_actions::address_focus_changed(&window);
            if let Some(browser) = content_view(&window).and_then(|view| view.browser()) {
                sync_address(&field, &browser);
            }
            // Focus moved to another control: hide the in-window suggestions.
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.address_blurred(&window, &suggestion_baseline(&field));
            }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, textfield: Option<&mut Textfield>) {
            let Some(field) = textfield else { return };
            if field.has_focus() == 0 {
                return;
            }
            let Some(window) = field.window() else { return };
            if let Some(draft) = with_address_units(field, CalculatorDraft::capture) {
                let Some(tabs) = self.tabs.upgrade() else { return };
                if !owns_address_field(&tabs, &window, field) {
                    return;
                }
                // Selection changes can also call OnAfterUserAction. In
                // particular, don't reopen an Escape-hidden identical draft.
                if self.last_calculator.borrow().as_ref() != Some(&draft)
                    || !tabs.calculator_draft_is_current(&window)
                {
                    self.draft_edited.set(true);
                    let result = draft.calculate();
                    *self.last_calculator.borrow_mut() = Some(draft);
                    tabs.show_address_calculation(&window, result);
                }
                return;
            }
            *self.last_calculator.borrow_mut() = None;
            let text = field_text(field);
            if !self.draft_edited.get() {
                self.draft_edited.set(
                    content_view(&window)
                        .and_then(|view| view.browser())
                        .is_some_and(|browser| displayed_address(&browser) != text),
                );
            }
            if let Some(tabs) = self.tabs.upgrade() {
                // Only read the raw text; matching never touches the network.
                tabs.address_edited(&window, &text);
            }
        }

        fn on_key_event(&self, textfield: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(field), Some(event)) = (textfield, event) else { return 0 };
            if !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
                return 0;
            }
            let Some(window) = field.window() else { return 0 };
            #[cfg(test)]
            super::window_fullscreen_fixture::address_key(&window, field, event);
            // The current field text, not the visibility or validity of its
            // preview, reserves every Return variant before either submit path.
            if event.windows_key_code == KEY_ENTER
                && with_address_units(field, calculator_claims_units)
            {
                return 1;
            }
            if let Some(eligible) = address_new_tab_key(event) {
                if eligible && self.draft_edited.get() && let Some(tabs) = self.tabs.upgrade() {
                    open_typed_address_in_new_tab(&tabs, &window, field);
                }
                return 1;
            }
            // A visible list claims vertical arrows, highlighted Enter and
            // the first Escape. Caret keys only clear an owned editor's highlight.
            if field.has_focus() != 0
                && let Some(key) = suggestion_key(event)
                && let Some(tabs) = self.tabs.upgrade()
                && (key != SuggestionKey::ClearHighlight
                    || owns_address_field(&tabs, &window, field))
                && tabs.address_key(&window, key)
            {
                return 1;
            }
            let Some(webview) = content_view(&window) else { return 0 };
            let Some(browser) = webview.browser() else { return 0 };
            match event.windows_key_code {
                KEY_ENTER => {
                    let text = CefString::from(&field.text()).to_string();
                    let Some(target) = input_destination(&text) else {
                        field.select_all(0);
                        return 1;
                    };
                    if let Some(frame) = browser.main_frame() {
                        frame.load_url(Some(&CefString::from(target.as_str())));
                        webview.request_focus();
                    }
                    1
                }
                KEY_ESCAPE => {
                    sync_address(field, &browser);
                    webview.request_focus();
                    1
                }
                _ => 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_toolbar_cycle_accepts_only_initial_control_page_keys() {
        let down = KeyEventType::RAWKEYDOWN;
        let ctrl = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        let locks = EventFlags::CEF_EVENTFLAG_CAPS_LOCK_ON.0
            | EventFlags::CEF_EVENTFLAG_NUM_LOCK_ON.0
            | EventFlags::CEF_EVENTFLAG_SCROLL_LOCK_ON.0;
        assert_eq!(
            toolbar_cycle_key(down, KEY_PAGE_UP, ctrl | locks, 0),
            Some(Cycle::Backward)
        );
        assert_eq!(
            toolbar_cycle_key(down, KEY_PAGE_DOWN, ctrl, 0),
            Some(Cycle::Forward)
        );
        assert_eq!(toolbar_cycle_key(down, KEY_PAGE_DOWN, locks, 0), None);
        assert_eq!(toolbar_cycle_key(down, KEY_RIGHT, ctrl, 0), None);
        assert_eq!(toolbar_cycle_key(down, KEY_PAGE_DOWN, ctrl, 1), None);
        for kind in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            assert_eq!(toolbar_cycle_key(kind, KEY_PAGE_DOWN, ctrl, 0), None);
        }
        for flag in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
            EventFlags::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            assert_eq!(toolbar_cycle_key(down, KEY_PAGE_UP, ctrl | flag.0, 0), None);
        }
    }

    #[test]
    fn native_toolbar_rasters_keep_shape_and_disabled_contrast_at_both_densities() {
        for scale in [1, 2] {
            let edge = ToolbarGlyph::EDGE * scale;
            let rgba = 0xff20_2124;
            for glyph in [
                ToolbarGlyph::Back,
                ToolbarGlyph::Forward,
                ToolbarGlyph::Home,
            ] {
                let enabled = glyph.raster(rgba, u8::MAX, scale);
                let disabled = glyph.raster(rgba, ToolbarGlyph::OPACITY_DISABLED, scale);
                assert_eq!(enabled.len(), edge * edge * 4);
                assert_eq!(disabled.len(), enabled.len());
                let (enabled_pixels, enabled_tail) = enabled.as_chunks::<4>();
                let (disabled_pixels, disabled_tail) = disabled.as_chunks::<4>();
                assert!(enabled_tail.is_empty() && disabled_tail.is_empty());
                assert!(enabled_pixels.iter().any(|p| p[3] == u8::MAX));
                assert!(enabled_pixels.iter().any(|p| (1..255).contains(&p[3])));
                assert!(
                    disabled_pixels
                        .iter()
                        .all(|p| p[3] <= ToolbarGlyph::OPACITY_DISABLED)
                );
                for step in 0..edge {
                    assert_eq!(enabled[(step * edge) * 4 + 3], 0);
                    assert_eq!(enabled[(step * edge + edge - 1) * 4 + 3], 0);
                    assert_eq!(enabled[step * 4 + 3], 0);
                    assert_eq!(enabled[((edge - 1) * edge + step) * 4 + 3], 0);
                }
            }
            let left = ToolbarGlyph::Back.raster(rgba, u8::MAX, scale);
            let right = ToolbarGlyph::Forward.raster(rgba, u8::MAX, scale);
            for y in 0..edge {
                for x in 0..edge {
                    assert_eq!(
                        left[(y * edge + x) * 4 + 3],
                        right[(y * edge + edge - 1 - x) * 4 + 3]
                    );
                }
            }
        }
    }

    #[test]
    fn calculator_claims_literal_prefix_without_decoding_oversized_drafts() {
        for input in ["=", "=4+9", "=example.invalid", "=日"] {
            assert!(calculator_claims_units(
                &input.encode_utf16().collect::<Vec<_>>()
            ));
        }
        for input in ["", " =4+9", "＝4+9", "example.invalid"] {
            assert!(!calculator_claims_units(
                &input.encode_utf16().collect::<Vec<_>>()
            ));
        }
        let mut large = vec![u16::from(b'=')];
        large.extend(std::iter::repeat_n(u16::from(b'1'), MAX_INPUT_BYTES));
        let captured = CalculatorDraft::capture(&large).unwrap();
        assert!(matches!(&captured, CalculatorDraft::Oversized));
        assert!(matches!(captured.calculate(), Calculation::Invalid));
        for input in ["=example.invalid", "  =example.invalid", "=1+2"] {
            assert!(input_destination(input).is_none());
        }
    }

    #[test]
    fn address_alt_enter_never_falls_through_for_rejected_variants() {
        let alt = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0;
        let mut event = KeyEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_ENTER,
            is_system_key: 1,
            modifiers: alt,
            ..KeyEvent::default()
        };
        assert_eq!(address_new_tab_key(&event), Some(true));
        for blocked in [
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0,
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
            EventFlags::CEF_EVENTFLAG_IS_REPEAT.0,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0,
        ] {
            event.modifiers = alt | blocked;
            assert_eq!(address_new_tab_key(&event), Some(false));
        }
        event.modifiers = EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
        assert_eq!(address_new_tab_key(&event), Some(false));
        event.modifiers = alt;
        event.type_ = KeyEventType::KEYDOWN;
        assert_eq!(address_new_tab_key(&event), Some(false));
        event.type_ = KeyEventType::RAWKEYDOWN;
        event.is_system_key = 0;
        assert_eq!(address_new_tab_key(&event), Some(false));
        event.modifiers = 0;
        assert_eq!(address_new_tab_key(&event), None);
    }

    fn shortcut_event(key: i32) -> KeyboardInputEvent {
        KeyboardInputEvent {
            type_: KeyEventType::RAWKEYDOWN,
            modifiers: EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
            windows_key_code: key,
            ..KeyboardInputEvent::default()
        }
    }

    #[test]
    fn exact_alt_chords_include_system_keys_and_single_press_only() {
        let mut back = shortcut_event(37);
        back.is_system_key = 1;
        assert_eq!(
            page_shortcut(&back, false),
            Some(Shortcut::Run(PageNavigation::Back))
        );
        assert_eq!(
            page_shortcut(&shortcut_event(39), false),
            Some(Shortcut::Run(PageNavigation::Forward))
        );
        let mut home = shortcut_event(36);
        assert_eq!(
            page_shortcut(&home, false),
            Some(Shortcut::Run(PageNavigation::Home))
        );
        home.modifiers |= EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(page_shortcut(&home, false), Some(Shortcut::IgnoreRepeat));
        home.type_ = KeyEventType::KEYUP;
        assert_eq!(page_shortcut(&home, false), None);
    }

    #[test]
    fn close_window_requires_one_exact_ordinary_noneditable_ctrl_shift_w_key() {
        let mut event = shortcut_event(KEY_W);
        let chord =
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0 | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0;
        event.modifiers = chord;
        assert_eq!(
            page_shortcut(&event, false),
            Some(Shortcut::CloseNormalWindow)
        );
        assert_eq!(page_shortcut(&event, true), None);
        event.modifiers = chord | EventFlags::CEF_EVENTFLAG_CAPS_LOCK_ON.0;
        assert_eq!(
            page_shortcut(&event, false),
            Some(Shortcut::CloseNormalWindow)
        );
        event.modifiers = chord | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));

        for extra in [
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_FN_DOWN,
            EventFlags::CEF_EVENTFLAG_SYMBOL_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
            EventFlags::CEF_EVENTFLAG_LEFT_MOUSE_BUTTON,
            EventFlags::CEF_EVENTFLAG_FROM_TOUCH,
        ] {
            event.modifiers = chord | extra.0;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        assert_eq!(page_shortcut(&event, false), None);
        event.modifiers = chord;
        event.is_system_key = 1;
        assert_eq!(page_shortcut(&event, false), None);
        event.is_system_key = 0;
        for phase in [
            KeyEventType::KEYDOWN,
            KeyEventType::CHAR,
            KeyEventType::KEYUP,
        ] {
            event.type_ = phase;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn page_shortcuts_leave_editable_text_other_modifiers_and_other_events_alone() {
        let mut event = shortcut_event(37);
        assert_eq!(page_shortcut(&event, true), None);
        assert_eq!(page_shortcut(&shortcut_event(65), false), None);
        for extra in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
        ] {
            event.modifiers = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0 | extra;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = 0;
        assert_eq!(page_shortcut(&event, false), None);
        event.modifiers = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0;
        for other in [KeyEventType::KEYDOWN, KeyEventType::CHAR] {
            event.type_ = other;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn new_window_matches_only_one_exact_control_n_page_press() {
        let mut event = shortcut_event(KEY_N);
        let control = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        event.modifiers = control;
        assert_eq!(
            page_shortcut(&event, false),
            Some(Shortcut::NewNormalWindow)
        );
        assert_eq!(page_shortcut(&event, true), None);
        for wrong in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
            EventFlags::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            event.modifiers = control | wrong.0;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = 0;
        assert_eq!(page_shortcut(&event, false), None);
        event.modifiers = control;
        event.is_system_key = 1;
        assert_eq!(page_shortcut(&event, false), None);
        event.is_system_key = 0;
        for phase in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = phase;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn f6_matches_only_a_plain_ordinary_page_press() {
        let mut event = shortcut_event(KEY_F6);
        event.modifiers = 0;
        event.is_system_key = 0;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::FocusAddress));
        assert_eq!(page_shortcut(&event, true), None);
        for wrong in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
        ] {
            event.modifiers = wrong.0;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
        assert_eq!(page_shortcut(&event, true), None);
        event.modifiers = 0;
        event.is_system_key = 1;
        assert_eq!(page_shortcut(&event, false), None);
        event.is_system_key = 0;
        for event_type in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = event_type;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn alt_d_matches_only_a_non_editing_page_system_press() {
        let alt = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0;
        let mut event = shortcut_event(KEY_D);
        event.modifiers = alt;
        event.is_system_key = 1;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::FocusAddress));
        assert_eq!(page_shortcut(&event, true), None);
        for wrong in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
        ] {
            event.modifiers = alt | wrong.0;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = alt | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
        event.modifiers = alt;
        event.is_system_key = 0;
        assert_eq!(page_shortcut(&event, false), None);
        event.is_system_key = 1;
        for event_type in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = event_type;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn ordinary_reload_keys_require_exact_non_editing_initial_presses() {
        let control = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        let wrong_modifiers = [
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
        ];

        for (key, mods) in [(KEY_R, control), (KEY_F5, 0)] {
            let mut event = shortcut_event(key);
            event.modifiers = mods;
            assert_eq!(page_shortcut(&event, false), Some(Shortcut::Reload));
            assert_eq!(page_shortcut(&event, true), None);
            for extra in wrong_modifiers {
                event.modifiers = mods | extra.0;
                assert_eq!(page_shortcut(&event, false), None);
            }
            event.modifiers = mods;
            event.is_system_key = 1;
            assert_eq!(page_shortcut(&event, false), None);
            event.is_system_key = 0;
            event.modifiers = mods | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
            assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
            assert_eq!(page_shortcut(&event, true), None);
            event.modifiers = mods;
            for event_type in [
                KeyEventType::KEYDOWN,
                KeyEventType::KEYUP,
                KeyEventType::CHAR,
            ] {
                event.type_ = event_type;
                assert_eq!(page_shortcut(&event, false), None);
            }
        }
        let mut event = shortcut_event(KEY_R);
        event.modifiers = 0;
        assert_eq!(page_shortcut(&event, false), None);
        let mut event = shortcut_event(KEY_F5);
        event.modifiers = control;
        assert_eq!(page_shortcut(&event, false), None);
    }

    #[test]
    fn reorder_uses_only_exact_ctrl_shift_page_keys_and_never_repeats_in_editors() {
        let mods =
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0 | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0;
        for (key, direction) in [
            (KEY_PAGE_UP, TabMove::Earlier),
            (KEY_PAGE_DOWN, TabMove::Later),
        ] {
            let mut event = shortcut_event(key);
            event.modifiers = mods;
            assert_eq!(
                page_shortcut(&event, false),
                Some(Shortcut::MoveTab(direction))
            );
            assert_eq!(page_shortcut(&event, true), None);
            event.modifiers |= EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
            assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
            for wrong in [
                0,
                mods | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
                mods | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
                mods | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
            ] {
                event.modifiers = wrong;
                assert_eq!(page_shortcut(&event, false), None);
            }
            event.modifiers = mods;
            event.type_ = KeyEventType::KEYUP;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn exact_control_page_keys_cycle_only_outside_editors() {
        let ctrl = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        for (key, direction) in [
            (KEY_PAGE_UP, Cycle::Backward),
            (KEY_PAGE_DOWN, Cycle::Forward),
        ] {
            let mut event = shortcut_event(key);
            assert_eq!(page_shortcut(&event, false), None, "bare Page key");
            event.modifiers = ctrl;
            assert_eq!(
                page_shortcut(&event, false),
                Some(Shortcut::SelectTab(TabSelection::Relative(direction)))
            );
            assert_eq!(page_shortcut(&event, true), None, "editor");
            event.modifiers = ctrl | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
            assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
            for extra in [
                EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
                EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
                EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
                EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0,
            ] {
                event.modifiers = ctrl | extra;
                assert_eq!(page_shortcut(&event, false), None);
            }
            event.modifiers = ctrl;
            event.is_system_key = 1;
            assert_eq!(page_shortcut(&event, false), None);
            event.is_system_key = 0;
            for kind in [
                KeyEventType::KEYDOWN,
                KeyEventType::KEYUP,
                KeyEventType::CHAR,
            ] {
                event.type_ = kind;
                assert_eq!(page_shortcut(&event, false), None);
            }
        }
    }

    #[test]
    fn exact_control_digits_target_six_logical_slots_outside_editors() {
        let ctrl = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        for (index, key) in (KEY_ONE..=KEY_SIX).enumerate() {
            let mut event = shortcut_event(key);
            event.modifiers = ctrl;
            assert_eq!(
                page_shortcut(&event, false),
                Some(Shortcut::SelectTab(TabSelection::Ordinal(index)))
            );
            assert_eq!(page_shortcut(&event, true), None);
            event.modifiers |= EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
            assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
            for modifier in [
                EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
                EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
                EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
                EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
            ] {
                event.modifiers = ctrl | modifier;
                assert_eq!(page_shortcut(&event, false), None);
            }
            event.modifiers = ctrl;
            for kind in [
                KeyEventType::KEYDOWN,
                KeyEventType::KEYUP,
                KeyEventType::CHAR,
            ] {
                event.type_ = kind;
                assert_eq!(page_shortcut(&event, false), None);
            }
        }
        for key in [0x30, 0x37, 0x61] {
            let mut event = shortcut_event(key);
            event.modifiers = ctrl;
            assert_eq!(page_shortcut(&event, false), None);
        }
    }

    #[test]
    fn control_nine_selects_the_last_tab_only_for_an_ordinary_page_key() {
        let ctrl = EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0;
        let mut event = shortcut_event(KEY_NINE);
        event.modifiers = ctrl;
        assert_eq!(
            page_shortcut(&event, false),
            Some(Shortcut::SelectTab(TabSelection::Last))
        );
        assert_eq!(page_shortcut(&event, true), None);
        event.modifiers = ctrl | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
        assert_eq!(page_shortcut(&event, false), Some(Shortcut::IgnoreRepeat));
        for extra in [
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0,
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
        ] {
            event.modifiers = ctrl | extra;
            assert_eq!(page_shortcut(&event, false), None);
        }
        event.modifiers = ctrl;
        event.is_system_key = 1;
        assert_eq!(page_shortcut(&event, false), None);
        event.is_system_key = 0;
        for kind in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = kind;
            assert_eq!(page_shortcut(&event, false), None);
        }
        let mut no_control = shortcut_event(KEY_NINE);
        no_control.modifiers = 0;
        assert_eq!(page_shortcut(&no_control, false), None);
    }

    #[test]
    fn only_plain_physical_horizontal_arrows_clear_the_address_highlight() {
        for key in [KEY_LEFT, KEY_RIGHT] {
            let mut event = KeyEvent {
                type_: KeyEventType::RAWKEYDOWN,
                windows_key_code: key,
                ..KeyEvent::default()
            };
            assert_eq!(suggestion_key(&event), Some(SuggestionKey::ClearHighlight));
            event.modifiers = EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
            assert_eq!(suggestion_key(&event), Some(SuggestionKey::ClearHighlight));
            for flag in [
                EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
                EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0,
                EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
                EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
                EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
                EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0,
            ] {
                event.modifiers = flag;
                assert_eq!(suggestion_key(&event), None);
            }
            event.modifiers = 0;
            event.is_system_key = 1;
            assert_eq!(suggestion_key(&event), None);
            event.is_system_key = 0;
            for kind in [
                KeyEventType::KEYDOWN,
                KeyEventType::KEYUP,
                KeyEventType::CHAR,
            ] {
                event.type_ = kind;
                assert_eq!(suggestion_key(&event), None);
            }
        }
    }

    #[test]
    fn load_button_revalidates_the_visible_intent_before_dispatch() {
        assert_eq!(LoadAction::for_loading(false).label(), "Reload");
        assert_eq!(LoadAction::for_loading(true).label(), "Stop");
        let reload = LoadAction::for_press(false, "Reload");
        assert_eq!(reload, Some(LoadAction::Reload));
        assert_eq!(LoadAction::for_press(true, "Stop"), Some(LoadAction::Stop));
        assert_eq!(LoadAction::for_press(false, "Stop"), None);
        assert_eq!(LoadAction::for_press(true, "Reload"), None);
        assert_eq!(LoadAction::for_press(true, ""), None);
    }

    #[test]
    fn compact_controls_retain_full_names_and_revalidate_the_shown_load_action() {
        assert_eq!(LoadAction::Reload.visual(Density::Compact), "↻");
        assert_eq!(LoadAction::Stop.visual(Density::Compact), "×");
        assert_eq!(LoadAction::Reload.label(), "Reload");
        assert_eq!(LoadAction::Stop.label(), "Stop");
        assert_eq!(LoadAction::for_press(false, "↻"), Some(LoadAction::Reload));
        assert_eq!(LoadAction::for_press(true, "×"), Some(LoadAction::Stop));
        assert_eq!(LoadAction::for_press(false, "×"), None);
        assert_eq!(LoadAction::for_press(true, "↻"), None);
    }

    #[test]
    fn responsive_controls_keep_compact_editor_room_and_use_concept_icon_widths() {
        assert_eq!(Density::for_width(0), Density::Wide);
        assert_eq!(Density::for_width(519), Density::Compact);
        assert_eq!(Density::for_width(520), Density::Wide);
        assert_eq!(Density::for_width(719).button_width(), 76);
        assert_eq!(Density::for_width(720).button_width(), 32);
        assert_eq!(Density::for_width(1000).button_width(), 32);
        assert_eq!(8 + 4 * (CONCEPT_BUTTON_WIDTH + 4), 152);
        let four_buttons = 4 * Density::for_width(320).button_width();
        assert_eq!(320 - four_buttons - 4 * 6 - 2 * 8, 128);
    }

    #[test]
    fn explicit_http_and_safe_bare_hosts_are_navigable() {
        for (typed, expected) in [
            (
                "http://127.0.0.1:8000/local?q=fixture",
                "http://127.0.0.1:8000/local?q=fixture",
            ),
            ("  Example.test/path  ", "https://example.test/path"),
            ("localhost:4321", "https://localhost:4321/"),
        ] {
            assert_eq!(input_destination(typed).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn never_turns_text_into_remote_search_or_a_privileged_navigation() {
        for typed in [
            "a search query",
            "javascript:alert(1)",
            "file:///tmp/sample",
            "data:text/html,example",
            launch::start_page(),
            "//example.test",
            "https://name:secret@example.test/",
            "help",
        ] {
            assert!(input_destination(typed).is_none(), "{typed:?}");
        }
    }

    #[test]
    fn address_display_represents_only_supported_current_pages() {
        assert_eq!(
            visible_address("HTTPS://Example.test"),
            "https://example.test/"
        );
        assert!(visible_address("data:text/html,Symul").is_empty());
        assert!(visible_address("https://name:secret@example.test/").is_empty());
    }
}
