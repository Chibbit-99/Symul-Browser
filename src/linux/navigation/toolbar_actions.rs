//! Three optional native buttons. No route is registered by this module.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use crate::linux::{appearance::ConceptColors, tabs::Tabs};

use super::{
    ADDRESS, ADDRESS_CAPSULE, ADDRESS_SURROUND, CONCEPT_TRAILING, Stroke, TOOLBAR, address_clip,
    fits_about_toolbar, on_stroke,
};

const STAR_ID: i32 = 1131;
const EXTENSIONS_ID: i32 = 1132;
const DOWNLOADS_ID: i32 = 1133;
const STAR_WIDTH: i32 = 28;
const TRAILING_WIDTH: i32 = 32;
const HEIGHT: i32 = 34;
const SMALL_ART: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::linux) enum Action {
    Bookmark,
    Extensions,
    Downloads,
}

impl Action {
    const ALL: [Self; 3] = [Self::Bookmark, Self::Extensions, Self::Downloads];

    fn id(self) -> i32 {
        match self {
            Self::Bookmark => STAR_ID,
            Self::Extensions => EXTENSIONS_ID,
            Self::Downloads => DOWNLOADS_ID,
        }
    }

    fn parent(self) -> i32 {
        match self {
            Self::Bookmark => ADDRESS_CAPSULE,
            Self::Extensions | Self::Downloads => CONCEPT_TRAILING,
        }
    }

    fn hit_width(self) -> i32 {
        if self == Self::Bookmark {
            STAR_WIDTH
        } else {
            TRAILING_WIDTH
        }
    }

    fn fallback(self) -> &'static str {
        match self {
            Self::Bookmark => "☆",
            Self::Extensions => "⊞",
            Self::Downloads => "↓",
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::linux) struct Route {
    pub name: &'static str,
    pub ready: fn(&Tabs, &Window) -> bool,
    // Revalidate the backend's own current document/operation receipt.
    // Toolbar identity does not authorize a save or any other mutation.
    pub activate: fn(&Rc<Tabs>, &Window, &Button),
}

pub(in crate::linux) struct Binding {
    action: Action,
    anchor: Panel,
    button: RefCell<Option<LabelButton>>,
    tabs: Weak<Tabs>,
    route: Route,
    dispatching: Rc<Cell<bool>>,
    reconciling: Cell<bool>,
    shown_palette: Cell<Option<Palette>>,
}

impl Binding {
    // Call from the owning Tabs when eligibility, appearance or size changes,
    // after navigation::window_resized. Batch window.layout() if any changed.
    pub fn sync(&self, window: &Window, colors: ConceptColors) -> bool {
        if !self.current_anchor(window) || self.reconciling.replace(true) {
            return false;
        }
        let _reconciling = Dispatch(&self.reconciling);
        let show = self.can_show(window);
        let Some(button) = self.snapshot() else {
            return show && !self.dispatching.get() && self.mount(window, colors);
        };
        let native = Button::from(&button);
        if show
            && attached(window, self.action, &native)
            && native.is_visible() != 0
            && native.is_enabled() != 0
        {
            self.paint(window, &button, colors);
            return false;
        }
        let was_visible = attached(window, self.action, &native) && native.is_visible() != 0;
        if attached(window, self.action, &native) {
            hide(window, &native);
        }
        // A backend can synchronously cause a refresh from its own callback.
        // Revoke immediately but do not remove/reparent its active CEF view.
        if self.dispatching.get() {
            return was_visible;
        }
        if attached(window, self.action, &native) && self.current_anchor(window) {
            self.anchor
                .remove_child_view(Some(&mut View::from(&button)));
        }
        self.button.replace(None);
        self.shown_palette.set(None);
        let mounted = show && self.mount(window, colors);
        was_visible || mounted
    }

    fn current_anchor(&self, window: &Window) -> bool {
        currently_on(ThreadId::UI) != 0
            && window.is_valid() != 0
            && window.is_closed() == 0
            && window
                .view_for_id(self.action.parent())
                .is_some_and(|mut actual| self.anchor.is_same(Some(&mut actual)) != 0)
    }

    fn can_show(&self, window: &Window) -> bool {
        fits_about_toolbar(window)
            && self.tabs.upgrade().is_some_and(|tabs| {
                tabs.normal_window_source()
                    .is_some_and(|(owner, _)| owner.is_same(Some(&mut View::from(window))) != 0)
                    && (self.route.ready)(&tabs, window)
            })
    }

    fn paint(&self, window: &Window, button: &LabelButton, colors: ConceptColors) {
        let palette = Palette::from_window(window, colors, self.action);
        if self.shown_palette.get() != Some(palette) {
            paint_art(button, self.action, palette, self.route.name);
            self.shown_palette.set(Some(palette));
        }
    }

    fn snapshot(&self) -> Option<LabelButton> {
        self.button.try_borrow().ok()?.clone()
    }

    fn mount(&self, window: &Window, colors: ConceptColors) -> bool {
        if !self.current_anchor(window) || self.dispatching.get() || self.snapshot().is_some() {
            return false;
        }
        let Some(button) = build(
            window,
            self.action,
            self.tabs.clone(),
            self.route,
            Rc::clone(&self.dispatching),
        ) else {
            return false;
        };
        self.button.replace(Some(button.clone()));
        let native = Button::from(&button);
        if !attached(window, self.action, &native) || !self.can_show(window) {
            return false;
        }
        self.paint(window, &button, colors);
        native.set_enabled(1);
        native.set_visible(1);
        if self.action == Action::Bookmark {
            address_clip::sync(window);
        }
        true
    }

    pub fn focus(&self, window: &Window) -> bool {
        let Some(button) = self.snapshot().map(|label| Button::from(&label)) else {
            return false;
        };
        if !self.owns(window, &button) {
            return false;
        }
        button.request_focus();
        button.has_focus() != 0 && self.owns(window, &button)
    }

    pub fn owns(&self, window: &Window, source: &Button) -> bool {
        self.current_anchor(window)
            && self
                .snapshot()
                .is_some_and(|button| button.is_same(Some(&mut View::from(source))) != 0)
            && owns(window, self.action, source)
    }
}

pub(in crate::linux) fn install(
    window: &Window,
    tabs: Weak<Tabs>,
    action: Action,
    route: Route,
) -> Option<Binding> {
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || window.view_for_id(action.id()).is_some()
        || route.name.is_empty()
    {
        return None;
    }
    tabs.upgrade()?;
    let anchor = window.view_for_id(action.parent())?.as_panel()?;
    Some(Binding {
        action,
        anchor,
        button: RefCell::new(None),
        tabs,
        route,
        dispatching: Rc::default(),
        reconciling: Cell::default(),
        shown_palette: Cell::new(None),
    })
}

fn build(
    window: &Window,
    action: Action,
    tabs: Weak<Tabs>,
    route: Route,
    dispatching: Rc<Cell<bool>>,
) -> Option<LabelButton> {
    if window.view_for_id(action.id()).is_some() {
        return None;
    }
    let parent = window.view_for_id(action.parent())?.as_panel()?;
    let mut delegate = ActionButton::new(action, tabs, route, dispatching);
    let button = label_button_create(
        Some(&mut delegate),
        Some(&CefString::from(action.fallback())),
    )?;
    button.set_id(action.id());
    button.set_visible(0);
    button.set_enabled(0);
    button.set_focusable(1);
    button.set_background_color(0);
    button.set_insets(Some(&Insets::default()));
    button.set_horizontal_alignment(HorizontalAlignment::CENTER);
    set_name(&button, route.name);
    let mut view = View::from(&button);
    let index = match action {
        Action::Bookmark => i32::try_from(parent.child_view_count()).ok()?,
        Action::Extensions => 0,
        Action::Downloads => i32::from(
            parent
                .child_view_at(0)
                .is_some_and(|v| v.id() == EXTENSIONS_ID),
        ),
    };
    parent.add_child_view_at(Some(&mut view), index);
    Some(button)
}

fn set_name(button: &LabelButton, name: &str) {
    let name = CefString::from(name);
    button.set_accessible_name(Some(&name));
    button.set_tooltip_text(Some(&name));
}

fn attached(window: &Window, action: Action, source: &Button) -> bool {
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || source.is_valid() == 0
        || source.is_attached() == 0
    {
        return false;
    }
    let Some(projected) = window.view_for_id(action.id()) else {
        return false;
    };
    let Some(parent) = window.view_for_id(action.parent()) else {
        return false;
    };
    let Some(mut source_parent) = source.parent_view() else {
        return false;
    };
    let Some(mut toolbar) = window.view_for_id(TOOLBAR) else {
        return false;
    };
    let Some(actual_parent) = parent.parent_view() else {
        return false;
    };
    let chain = if action == Action::Bookmark {
        let Some(mut surround) = window.view_for_id(ADDRESS_SURROUND) else {
            return false;
        };
        actual_parent.is_same(Some(&mut surround)) != 0
            && surround
                .parent_view()
                .is_some_and(|v| v.is_same(Some(&mut toolbar)) != 0)
    } else {
        actual_parent.is_same(Some(&mut toolbar)) != 0
    };
    chain
        && projected.is_same(Some(&mut View::from(source))) != 0
        && parent.is_same(Some(&mut source_parent)) != 0
        && source
            .window()
            .is_some_and(|w| w.is_same(Some(&mut View::from(window))) != 0)
}

pub(in crate::linux) fn owns(window: &Window, action: Action, source: &Button) -> bool {
    attached(window, action, source)
        && window.is_active() != 0
        && fits_about_toolbar(window)
        && source.is_drawn() != 0
        && source.is_enabled() != 0
        && source.is_focusable() != 0
}

pub(super) fn bookmark_visible(window: &Window) -> bool {
    fits_about_toolbar(window)
        && window
            .view_for_id(STAR_ID)
            .and_then(|view| view.as_button())
            .is_some_and(|button| {
                button.is_visible() != 0
                    && button.is_enabled() != 0
                    && attached(window, Action::Bookmark, &button)
            })
}

pub(super) fn address_focus_changed(window: &Window) {
    let Some(button) = window
        .view_for_id(STAR_ID)
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    else {
        return;
    };
    if !bookmark_visible(window) {
        return;
    }
    let Some(toolbar) = window.view_for_id(TOOLBAR) else {
        return;
    };
    let palette = Palette::from_editor(window, toolbar.background_color());
    paint_art(&button, Action::Bookmark, palette, "Bookmarks");
}

pub(super) fn hide_outside_concept(window: &Window) {
    for action in Action::ALL {
        if let Some(button) = window
            .view_for_id(action.id())
            .and_then(|view| view.as_button())
            && attached(window, action, &button)
        {
            hide(window, &button);
        }
    }
}

fn hide(window: &Window, button: &Button) {
    let focused = button.has_focus() != 0;
    button.set_enabled(0);
    button.set_visible(0);
    if button.id() == STAR_ID {
        address_clip::sync(window);
    }
    if focused
        && window.is_active() != 0
        && let Some(editor) = window.view_for_id(ADDRESS)
        && editor.is_drawn() != 0
    {
        // Returning from a removed control does not select or rewrite text.
        editor.request_focus();
    }
}

struct Dispatch<'a>(&'a Cell<bool>);

impl Drop for Dispatch<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

wrap_button_delegate! {
    struct ActionButton {
        action: Action,
        tabs: Weak<Tabs>,
        route: Route,
        dispatching: Rc<Cell<bool>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.action.hit_width(), height: HEIGHT }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(0);
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(button), Some(tabs)) = (button, self.tabs.upgrade())
                && let Some(window) = button.window()
                && owns(&window, self.action, button)
                && let Some((mounted, browser)) = tabs.normal_window_source()
                && mounted.is_same(Some(&mut View::from(&window))) != 0
                && (self.route.ready)(&tabs, &window)
                && owns(&window, self.action, button)
                && tabs.normal_window_source().is_some_and(|(now, id)| {
                    id == browser && now.is_same(Some(&mut View::from(&window))) != 0
                })
            {
                if self.dispatching.replace(true) {
                    return;
                }
                let _dispatch = Dispatch(&self.dispatching);
                (self.route.activate)(&tabs, &window, button);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Palette {
    text: u32,
    field: u32,
    border: u32,
    focus: Option<u32>,
    toolbar: u32,
}

impl Palette {
    fn from_window(window: &Window, colors: ConceptColors, action: Action) -> Self {
        if action == Action::Bookmark {
            Self::from_editor(window, colors.toolbar)
        } else {
            Self {
                text: colors.text,
                field: 0,
                border: 0,
                focus: None,
                toolbar: colors.toolbar,
            }
        }
    }

    fn from_editor(window: &Window, toolbar: u32) -> Self {
        use sys::cef_color_id_t as Color;
        let field = window.view_for_id(ADDRESS);
        let color = |id: Color, fallback| {
            field.as_ref().map_or(fallback, |view| {
                let value = view.theme_color(id as i32);
                if value >> 24 == 255 && value != 0xffff_0000 {
                    value
                } else {
                    fallback
                }
            })
        };
        let dark = toolbar == 0xff35_363a;
        let field_color = color(
            Color::CEF_ColorTextfieldBackground,
            if dark { 0xff1f_1f1f } else { 0xffff_ffff },
        );
        let [_, red, green, blue] = field_color.to_be_bytes().map(u32::from);
        // Keep crisp Symul chrome ink over the actual native editor fill.
        // CEF's default field foreground can differ from our icon palette.
        let text = if 2 * red + 5 * green + blue >= 8 * 128 {
            0xff20_2124
        } else {
            0xffe8_eaed
        };
        Self {
            text,
            field: field_color,
            border: color(
                Color::CEF_ColorTextfieldOutline,
                if dark { 0xff75_7575 } else { 0xff74_7775 },
            ),
            focus: field
                .as_ref()
                .filter(|view| view.has_focus() != 0)
                .map(|_| {
                    color(
                        Color::CEF_ColorFocusableBorderFocused,
                        if dark { 0xff8a_b4f8 } else { 0xff0b_57d0 },
                    )
                }),
            toolbar,
        }
    }
}

fn paint_art(button: &LabelButton, action: Action, palette: Palette, name: &str) {
    if let Some(mut idle) = icon(action, palette, false) {
        button.set_image(ButtonState::NORMAL, Some(&mut idle));
        let mut hover = icon(action, palette, true);
        button.set_image(ButtonState::HOVERED, hover.as_mut());
        button.set_image(ButtonState::PRESSED, hover.as_mut());
        button.set_text(Some(&CefString::from("")));
    } else {
        for state in [
            ButtonState::NORMAL,
            ButtonState::HOVERED,
            ButtonState::PRESSED,
        ] {
            button.set_image(state, None);
        }
        button.set_text(Some(&CefString::from(action.fallback())));
    }
    button.set_enabled_text_colors(palette.text);
    set_name(button, name);
}

fn art_size(action: Action) -> (usize, usize) {
    if action == Action::Bookmark {
        (STAR_WIDTH as usize, HEIGHT as usize)
    } else {
        (SMALL_ART, SMALL_ART)
    }
}

fn icon(action: Action, palette: Palette, hot: bool) -> Option<Image> {
    let image = image_create()?;
    let (w, h) = art_size(action);
    for scale in [1, 2] {
        if image.add_bitmap(
            scale as f32,
            (w * scale) as i32,
            (h * scale) as i32,
            ColorType::RGBA_8888,
            AlphaType::POSTMULTIPLIED,
            Some(&raster(action, palette, hot, scale)),
        ) == 0
        {
            return None;
        }
    }
    Some(image)
}

fn raster(action: Action, palette: Palette, hot: bool, scale: usize) -> Vec<u8> {
    let (width, height) = art_size(action);
    let mut out = Vec::with_capacity(width * height * scale * scale * 4);
    for y in 0..height * scale {
        for x in 0..width * scale {
            let (mut red, mut green, mut blue, mut count) = (0_u16, 0_u16, 0_u16, 0_u16);
            for dy in [0.125, 0.375, 0.625, 0.875] {
                for dx in [0.125, 0.375, 0.625, 0.875] {
                    let px = (x as f32 + dx) / scale as f32;
                    let py = (y as f32 + dy) / scale as f32;
                    if let Some(color) = sample(action, palette, hot, (px, py)) {
                        let [_, r, g, b] = color.to_be_bytes();
                        red += u16::from(r);
                        green += u16::from(g);
                        blue += u16::from(b);
                        count += 1;
                    }
                }
            }
            let divisor = count.max(1);
            out.extend_from_slice(&[
                ((red + count / 2) / divisor) as u8,
                ((green + count / 2) / divisor) as u8,
                ((blue + count / 2) / divisor) as u8,
                ((count * 255 + 8) / 16) as u8,
            ]);
        }
    }
    out
}

fn sample(action: Action, colors: Palette, hot: bool, (x, y): (f32, f32)) -> Option<u32> {
    let (local_x, local_y) = if action == Action::Bookmark {
        (x - 6.0, y - 9.0)
    } else {
        (x, y)
    };
    if glyph(action, (local_x, local_y)) {
        return Some(colors.text);
    }
    if action != Action::Bookmark {
        return None;
    }
    // Match the native 8px corner on the single continuing outline. A
    // flat left edge is intentional: only the parent clips the editor's
    // unused right gutter; this real button never overlaps that receiver.
    let dx = (x - 20.0).max(0.0);
    let dy = (8.0 - y).max(y - 26.0).max(0.0);
    let arc = dx * dx + dy * dy;
    if arc >= 8.0 * 8.0 {
        return Some(colors.toolbar);
    }
    let fill = if hot && (x - 14.0).powi(2) + (y - 17.0).powi(2) < 100.0 {
        // Keep the tiny hover halo away from the join and capsule outline.
        blend_color(colors.field, colors.text, 7)
    } else {
        colors.field
    };
    Some(if arc >= 7.0 * 7.0 {
        colors.focus.unwrap_or(colors.border)
    } else {
        fill
    })
}

fn blend_color(base: u32, ink: u32, mix: u32) -> u32 {
    let channel = |shift: u32| -> u32 {
        let from = (base >> shift) & 255_u32;
        let toward = (ink >> shift) & 255_u32;
        let weighted = from * (100_u32 - mix) + toward * mix + 50_u32;
        (weighted / 100_u32) << shift
    };
    0xff00_0000_u32 | channel(16) | channel(8) | channel(0)
}

fn glyph(action: Action, point: (f32, f32)) -> bool {
    const STAR: &[(f32, f32)] = &[
        (8.0, 1.8),
        (9.8, 5.8),
        (14.2, 6.4),
        (11.0, 9.5),
        (11.8, 13.9),
        (8.0, 11.8),
        (4.2, 13.9),
        (5.0, 9.5),
        (1.8, 6.4),
        (6.2, 5.8),
        (8.0, 1.8),
    ];
    const PUZZLE: &[(f32, f32)] = &[
        (5.9, 4.6),
        (5.9, 3.0),
        (7.1, 2.0),
        (8.8, 2.0),
        (10.0, 3.0),
        (10.0, 4.6),
        (13.4, 4.6),
        (13.4, 7.1),
        (11.8, 7.1),
        (11.0, 8.4),
        (11.8, 9.5),
        (13.4, 9.5),
        (13.4, 13.4),
        (10.1, 13.4),
        (10.1, 11.9),
        (8.8, 11.1),
        (7.6, 11.9),
        (7.6, 13.4),
        (3.0, 13.4),
        (3.0, 9.7),
        (4.5, 9.7),
        (5.3, 8.4),
        (4.5, 7.1),
        (3.0, 7.1),
        (3.0, 4.6),
        (5.9, 4.6),
    ];
    const DOWNLOAD: &[Stroke] = &[
        ((8.0, 2.0), (8.0, 9.4)),
        ((5.1, 6.4), (8.0, 9.4)),
        ((10.9, 6.4), (8.0, 9.4)),
        ((2.5, 9.5), (2.5, 13.6)),
        ((2.5, 13.6), (13.5, 13.6)),
        ((13.5, 13.6), (13.5, 9.5)),
    ];
    match action {
        Action::Bookmark => STAR.windows(2).any(|p| on_stroke(point, (p[0], p[1]))),
        Action::Extensions => PUZZLE.windows(2).any(|p| on_stroke(point, (p[0], p[1]))),
        Action::Downloads => DOWNLOAD.iter().any(|&stroke| on_stroke(point, stroke)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_native_buttons_fit_the_existing_reserved_span() {
        assert_eq!(
            4 * TRAILING_WIDTH + 3 * 4,
            super::super::CONCEPT_TRAILING_WIDTH
        );
        for width in [720, 900] {
            let capsule_right = width - 8 - super::super::CONCEPT_TRAILING_WIDTH - 4 - 6;
            let star_left = capsule_right - STAR_WIDTH;
            let field_right = star_left;
            let field_left = 8 + 4 * TRAILING_WIDTH + 4 * 4 + 12;
            assert_eq!(
                (field_right - field_left, star_left - field_right),
                (width - 350, 0)
            );
        }
    }

    #[test]
    fn bookmark_cap_continues_the_field_without_a_left_border() {
        let palette = Palette {
            text: 0xffe8_eaed,
            field: 0xff1f_1f1f,
            border: 0xff75_7575,
            focus: None,
            toolbar: 0xff35_363a,
        };
        let cap = |x, y| sample(Action::Bookmark, palette, false, (x, y));
        assert_eq!(cap(0.5, 17.5), Some(palette.field));
        assert_eq!(cap(0.5, 0.5), Some(palette.border));
        assert_eq!(cap(0.5, 33.5), Some(palette.border));
        assert_eq!(cap(27.5, 17.5), Some(palette.border));
        assert_eq!(cap(27.5, 0.5), Some(palette.toolbar));
        assert_eq!(cap(27.5, 33.5), Some(palette.toolbar));
        assert_eq!(
            sample(Action::Bookmark, palette, true, (0.5, 17.5)),
            Some(palette.field)
        );
    }

    #[test]
    fn bookmark_uses_native_toolbar_outside_its_joined_cap() {
        let colors = Palette {
            text: 0xffee_eeef,
            field: 0xff20_2124,
            border: 0xff3c_4043,
            focus: None,
            toolbar: 0xff35_363a,
        };
        for action in Action::ALL {
            for scale in [1, 2] {
                let (w, h) = art_size(action);
                let bytes = raster(action, colors, false, scale);
                assert_eq!(bytes.len(), w * h * scale * scale * 4);
                let corner = (w * scale - 1) * 4;
                if action == Action::Bookmark {
                    assert_eq!(&bytes[corner..corner + 4], &[0x35, 0x36, 0x3a, 255]);
                } else {
                    assert_eq!(bytes[corner + 3], 0);
                    assert_eq!(bytes[3], 0);
                }
                assert!(bytes.as_chunks::<4>().0.contains(&[0xee, 0xee, 0xef, 255]));
            }
        }
    }
}
