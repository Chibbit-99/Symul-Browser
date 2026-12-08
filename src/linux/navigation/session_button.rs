//! One real local About control in the existing wide toolbar's reserved space.

use std::rc::Weak;

use cef::*;

use crate::linux::tabs::Tabs;

use super::{CONCEPT_TRAILING, TOOLBAR, fits_about_toolbar};

const ID: i32 = 1124;
const NAME: &str = "About Symul";
const HIT_SIZE: i32 = 32;
const ART_SIZE: usize = 28;
// A slightly deeper version of the concept's purple; the white symbol
// meets 5:1 on the normal disc at full coverage.
const PURPLE: u32 = 0xff6e_54ec;
const HOVER: u32 = 0xff62_46d8;
const PRESSED: u32 = 0xff55_39ca;

pub(super) fn build(tabs: Weak<Tabs>) -> Option<LabelButton> {
    let mut delegate = AboutToolbar::new(tabs);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from("i")))?;
    button.set_id(ID);
    button.set_focusable(1);
    button.set_horizontal_alignment(HorizontalAlignment::CENTER);
    button.set_insets(Some(&Insets::default()));
    button.set_background_color(0);
    if let Some(mut normal) = artwork(PURPLE) {
        button.set_image(ButtonState::NORMAL, Some(&mut normal));
        if let Some(mut hover) = artwork(HOVER) {
            button.set_image(ButtonState::HOVERED, Some(&mut hover));
        }
        if let Some(mut pressed) = artwork(PRESSED) {
            button.set_image(ButtonState::PRESSED, Some(&mut pressed));
        }
        button.set_text(Some(&CefString::from("")));
    }
    button.set_accessible_name(Some(&CefString::from(NAME)));
    button.set_tooltip_text(Some(&CefString::from(NAME)));
    Some(button)
}

fn current(window: &Window) -> Option<Button> {
    if currently_on(ThreadId::UI) == 0
        || window.is_valid() == 0
        || window.is_closed() != 0
        || window.is_active() == 0
        || !fits_about_toolbar(window)
    {
        return None;
    }
    let button = window.view_for_id(ID)?.as_button()?;
    if button.is_valid() == 0
        || button.is_enabled() == 0
        || button.is_attached() == 0
        || button.is_drawn() == 0
        || button.is_focusable() == 0
    {
        return None;
    }
    let mut own_window = View::from(window);
    let mut current_parent = button.parent_view()?;
    let mut toolbar = current_parent.parent_view()?;
    (button.window()?.is_same(Some(&mut own_window)) != 0
        && window
            .view_for_id(CONCEPT_TRAILING)?
            .is_same(Some(&mut current_parent))
            != 0
        && window.view_for_id(TOOLBAR)?.is_same(Some(&mut toolbar)) != 0)
        .then_some(button)
}

pub(super) fn owns(window: &Window, source: &Button) -> bool {
    let mut exact = View::from(source);
    current(window).is_some_and(|actual| actual.is_same(Some(&mut exact)) != 0)
}

pub(super) fn focus(window: &Window) -> bool {
    let Some(button) = current(window) else {
        return false;
    };
    button.request_focus();
    button.has_focus() != 0 && owns(window, &button)
}

wrap_button_delegate! {
    struct AboutToolbar {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: HIT_SIZE, height: HIT_SIZE }
        }

        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(0);
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.open_about_from_toolbar(&window, button);
            }
        }
    }
}

fn artwork(tone: u32) -> Option<Image> {
    let image = image_create()?;
    for scale in [1, 2] {
        let size = (ART_SIZE * scale) as i32;
        if image.add_bitmap(
            scale as f32,
            size,
            size,
            ColorType::RGBA_8888,
            AlphaType::POSTMULTIPLIED,
            Some(&raster(tone, scale)),
        ) == 0
        {
            return None;
        }
    }
    Some(image)
}

fn raster(tone: u32, scale: usize) -> Vec<u8> {
    let [_, red, green, blue] = tone.to_be_bytes();
    let size = ART_SIZE * scale;
    let mut pixels = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for col in 0..size {
            let (mut cover, mut ink) = (0_u16, 0_u16);
            for dy in [0.125, 0.375, 0.625, 0.875] {
                for dx in [0.125, 0.375, 0.625, 0.875] {
                    let x = (col as f32 + dx) / scale as f32 - 14.0;
                    let y = (row as f32 + dy) / scale as f32 - 14.0;
                    if x * x + y * y <= 13.7 * 13.7 {
                        cover += 1;
                        if session_mark(x, y) {
                            ink += 1;
                        }
                    }
                }
            }
            let blend = |channel: u8| {
                if cover == 0 {
                    return channel;
                }
                ((255 * ink + u16::from(channel) * (cover - ink) + cover / 2) / cover) as u8
            };
            pixels.extend_from_slice(&[
                blend(red),
                blend(green),
                blend(blue),
                ((cover * 255 + 8) / 16) as u8,
            ]);
        }
    }
    pixels
}

fn session_mark(x: f32, y: f32) -> bool {
    // Unidentified session/user outline, not a monogram or account image.
    let head = x * x + (y + 3.65) * (y + 3.65);
    let shoulders = x * x / (6.0 * 6.0) + (y - 6.0) * (y - 6.0) / (4.1 * 4.1);
    (2.45 * 2.45..=4.0 * 4.0).contains(&head)
        || (y <= 5.75 && (0.48..=1.0).contains(&shoulders))
        || ((5.0..=6.3).contains(&y) && x.abs() <= 5.75)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(argb: u32) -> f64 {
        let [_, red, green, blue] = argb.to_be_bytes();
        let linear = |byte: u8| {
            let value = f64::from(byte) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    #[test]
    fn every_native_disc_state_keeps_aa_corners_and_legible_session_art() {
        assert_eq!((HIT_SIZE, ART_SIZE), (32, 28));
        for purple in [PURPLE, HOVER, PRESSED] {
            assert!(1.05 / (luminance(purple) + 0.05) >= 5.0);
            for scale in [1, 2] {
                let side = ART_SIZE * scale;
                let image = raster(purple, scale);
                assert_eq!(image.len(), side * side * 4);
                assert_eq!(image[3], 0);
                let center = (side / 2 * side + side / 2) * 4;
                let [_, red, green, blue] = purple.to_be_bytes();
                assert_eq!(&image[center..center + 4], &[red, green, blue, 255]);
                assert!(
                    image
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| *pixel == [255; 4])
                );
            }
        }
    }
}
