//! Integer divider geometry for a native client area, independent of any UI.

use crate::SplitFraction;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dock {
    /// Move the divider toward the leading pane's minimum.
    Leading,
    /// Move the divider toward the trailing pane's minimum.
    Trailing,
}

/// Contiguous widths, measured from the client's leading edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaneWidths {
    leading: u32,
    gutter: u32,
    trailing: u32,
}

impl PaneWidths {
    pub fn leading(self) -> u32 {
        self.leading
    }

    pub fn gutter(self) -> u32 {
        self.gutter
    }

    pub fn trailing(self) -> u32 {
        self.trailing
    }

    /// The coordinate where the trailing pane begins.
    pub fn trailing_start(self) -> u32 {
        self.leading + self.gutter
    }

    /// Swap the realized panes without re-rounding their boundary.
    pub fn mirrored(self) -> Self {
        Self {
            leading: self.trailing,
            gutter: self.gutter,
            trailing: self.leading,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Divider {
    drawable: u32,
    gutter: u32,
    first_edge: u32,
    last_edge: u32,
}

impl Divider {
    /// Reserve the gutter and then enforce both pane minimums. Each pane
    /// needs at least one unit, even when the caller requests a zero minimum.
    pub fn fit(width: u32, gutter: u32, leading_min: u32, trailing_min: u32) -> Option<Self> {
        let drawable = width.checked_sub(gutter)?;
        let last_edge = drawable.checked_sub(trailing_min.max(1))?;
        let first_edge = leading_min.max(1);
        (first_edge <= last_edge).then_some(Self {
            drawable,
            gutter,
            first_edge,
            last_edge,
        })
    }

    /// Round once, favoring the leading pane on an exact half-unit tie.
    /// Native pane minimums can override the proposed fractional split.
    pub fn preferred(self, fraction: SplitFraction) -> PaneWidths {
        let edge = (f64::from(self.drawable) * fraction.get()).round() as i64;
        self.preview_pointer(edge)
    }

    /// Clamp a pointer coordinate relative to the client's leading edge.
    /// The coordinate denotes the beginning of the gutter, not its center.
    pub fn preview_pointer(self, edge: i64) -> PaneWidths {
        let edge = edge.clamp(i64::from(self.first_edge), i64::from(self.last_edge));
        self.at_edge(edge as u32)
    }

    /// Clamp an old edge into the current budget before applying a signed
    /// keyboard movement. A resize can make the supplied edge stale.
    pub fn preview_keyboard(self, edge: u32, delta: i64) -> PaneWidths {
        let anchor = edge.clamp(self.first_edge, self.last_edge);
        self.preview_pointer(i64::from(anchor).saturating_add(delta))
    }

    pub fn dock(self, toward: Dock) -> PaneWidths {
        self.at_edge(match toward {
            Dock::Leading => self.first_edge,
            Dock::Trailing => self.last_edge,
        })
    }

    fn at_edge(self, leading: u32) -> PaneWidths {
        PaneWidths {
            leading,
            gutter: self.gutter,
            trailing: self.drawable - leading,
        }
    }
}
