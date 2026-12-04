//! Semantic colors and spacing for native Symul chrome. The host supplies
//! system appearance; this module does not detect it or render anything.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Theme {
    Light,
    Dark,
}

impl ThemePreference {
    /// Unknown system appearance falls back to light. Explicit settings win.
    pub const fn resolve(self, system: Option<Theme>) -> Theme {
        match self {
            Self::System => match system {
                Some(theme) => theme,
                None => Theme::Light,
            },
            Self::Light => Theme::Light,
            Self::Dark => Theme::Dark,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Rgb {
    const fn from_rgb24(rgb: u32) -> Self {
        Self {
            red: (rgb >> 16) as u8,
            green: (rgb >> 8) as u8,
            blue: rgb as u8,
        }
    }

    /// Opaque 0xAARRGGBB for hosts that use packed ARGB colors.
    pub const fn to_opaque_argb(self) -> u32 {
        0xff00_0000 | ((self.red as u32) << 16) | ((self.green as u32) << 8) | self.blue as u32
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChromePalette {
    pub canvas: Rgb,
    pub bar: Rgb,
    pub selected_tab: Rgb,
    pub text: Rgb,
    pub muted_text: Rgb,
    pub control_edge: Rgb,
    pub focus_ring: Rgb,
}

impl Theme {
    pub const fn chrome_palette(self) -> ChromePalette {
        match self {
            Self::Light => ChromePalette {
                canvas: Rgb::from_rgb24(0xf3_f2_f8),
                bar: Rgb::from_rgb24(0xff_ff_ff),
                selected_tab: Rgb::from_rgb24(0xe7_de_f4),
                text: Rgb::from_rgb24(0x25_21_33),
                muted_text: Rgb::from_rgb24(0x51_4a_61),
                control_edge: Rgb::from_rgb24(0x76_69_85),
                focus_ring: Rgb::from_rgb24(0x54_31_9a),
            },
            Self::Dark => ChromePalette {
                canvas: Rgb::from_rgb24(0x18_16_20),
                bar: Rgb::from_rgb24(0x24_21_2f),
                selected_tab: Rgb::from_rgb24(0x39_2e_50),
                text: Rgb::from_rgb24(0xf7_f4_ff),
                muted_text: Rgb::from_rgb24(0xc9_c0_d7),
                control_edge: Rgb::from_rgb24(0x98_87_b0),
                focus_ring: Rgb::from_rgb24(0xd6_ba_fa),
            },
        }
    }
}

/// Logical dimensions shared by both themes, independent of display scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChromeSpacing {
    pub edge_inset: u8,
    pub control_gap: u8,
    pub minimum_control_height: u8,
    pub focus_width: u8,
}

pub const CHROME_SPACING: ChromeSpacing = ChromeSpacing {
    edge_inset: 8,
    control_gap: 6,
    minimum_control_height: 36,
    focus_width: 2,
};
