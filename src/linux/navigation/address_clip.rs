//! Clip only the unused trailing gutter of the native address editor when the
//! eligible bookmark button continues its outline. The editor keeps its native
//! background, border, focus, and caret; the star is a separate hit target.

use cef::*;

use super::{ADDRESS, ADDRESS_CAPSULE, toolbar_actions};

const ID: i32 = 1134;
const TRAILING_CLIP: i32 = 8;

pub(super) fn capsule() -> Option<Panel> {
    let mut delegate = AddressCapsule::new();
    let capsule = panel_create(Some(&mut delegate))?;
    capsule.set_background_color(0);
    Some(capsule)
}

pub(super) fn build(field: &Textfield) -> Option<Panel> {
    let mut delegate = AddressClip::new();
    let clip = panel_create(Some(&mut delegate))?;
    clip.set_id(ID);
    clip.set_background_color(0);
    clip.add_child_view(Some(&mut View::from(field)));
    Some(clip)
}

pub(super) fn sync(window: &Window) {
    if let Some(clip) = window.view_for_id(ID).and_then(|view| view.as_panel()) {
        layout(
            &clip,
            &clip.bounds(),
            toolbar_actions::bookmark_visible(window),
        );
    }
}

fn width_with_gutter(width: i32, trailing_inset: i32, bookmark: bool) -> i32 {
    if bookmark && width >= 64 && trailing_inset >= TRAILING_CLIP + 2 {
        width.saturating_add(TRAILING_CLIP)
    } else {
        width
    }
}

fn layout(clip: &Panel, bounds: &Rect, bookmark: bool) {
    let Some(field) = clip.child_view_at(0).filter(|field| field.id() == ADDRESS) else {
        return;
    };
    let width = width_with_gutter(bounds.width, field.insets().right, bookmark);
    let existing = field.bounds();
    if (existing.x, existing.y, existing.width, existing.height) != (0, 0, width, bounds.height) {
        field.set_bounds(Some(&Rect {
            x: 0,
            y: 0,
            width,
            height: bounds.height,
        }));
    }
}

// CEF assigns its default native background to a panel with no background
// during theme changes. Keep both backing panels explicitly transparent so
// the editor's already-rounded native edge reveals the app-owned toolbar.
fn keep_matte_transparent(view: Option<&mut View>) {
    if let Some(view) = view {
        view.set_background_color(0);
    }
}

wrap_panel_delegate! {
    struct AddressCapsule {}

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            keep_matte_transparent(view);
        }
    }

    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct AddressClip {}

    impl ViewDelegate {
        fn preferred_size(&self, view: Option<&mut View>) -> Size {
            view.and_then(|view| view.as_panel())
                .and_then(|panel| panel.child_view_at(0))
                .map_or_else(Size::default, |field| field.preferred_size())
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            keep_matte_transparent(view);
        }

        fn on_layout_changed(&self, view: Option<&mut View>, bounds: Option<&Rect>) {
            let (Some(clip), Some(bounds)) = (view.and_then(|view| view.as_panel()), bounds) else {
                return;
            };
            let joined = clip.parent_view().is_some_and(|parent| parent.id() == ADDRESS_CAPSULE)
                && clip.window().is_some_and(|window| toolbar_actions::bookmark_visible(&window));
            layout(&clip, bounds, joined);
        }
    }

    impl PanelDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bookmark_uses_the_native_gutter_without_clipping_an_editable_pixel() {
        assert_eq!(width_with_gutter(350, 10, true), 358);
        assert_eq!(width_with_gutter(350, 11, true), 358);
        assert_eq!(width_with_gutter(350, 9, true), 350);
        assert_eq!(width_with_gutter(350, 10, false), 350);
        assert_eq!(width_with_gutter(63, 10, true), 63);
    }
}
