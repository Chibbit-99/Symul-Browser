//! Validated, platform-independent layout decisions for fractional window space.

use std::str::FromStr;

/// A nonempty rectangle with finite coordinates and representable dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Frame {
    pub fn at(x: f64, y: f64, width: f64, height: f64) -> Option<Self> {
        Self::from_edges(x, y, x + width, y + height)
    }

    fn from_edges(left: f64, top: f64, right: f64, bottom: f64) -> Option<Self> {
        let width = right - left;
        let height = bottom - top;
        (width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0)
            .then_some(Self {
                left,
                top,
                right,
                bottom,
            })
    }

    pub fn edges(self) -> [f64; 4] {
        [self.left, self.top, self.right, self.bottom]
    }

    pub fn width(self) -> f64 {
        self.right - self.left
    }

    pub fn height(self) -> f64 {
        self.bottom - self.top
    }

    /// Shared area only; touching boundaries do not imply an overlap.
    pub fn intersection(self, other: Self) -> Option<Self> {
        Self::from_edges(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    fn hull(self, other: Self) -> Option<Self> {
        Self::from_edges(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayRegion {
    /// Smaller numbers get first choice. Ties preserve input order.
    pub priority: u16,
    pub frame: Frame,
}

/// Clip all regions to the viewport, then use the first ranked region and only
/// extend its bounding rectangle with later intersecting regions.
pub fn overlay_bounds(viewport: Frame, regions: &[OverlayRegion]) -> Option<Frame> {
    let mut visible: Vec<_> = regions
        .iter()
        .filter_map(|region| {
            viewport
                .intersection(region.frame)
                .map(|frame| (region.priority, frame))
        })
        .collect();
    visible.sort_by_key(|&(priority, _)| priority);
    let mut frames = visible.into_iter().map(|(_, frame)| frame);
    let first = frames.next()?;
    Some(frames.fold(first, |bounds, frame| {
        if bounds.intersection(frame).is_some() {
            bounds.hull(frame).unwrap_or(bounds)
        } else {
            bounds
        }
    }))
}

pub const MIN_SPLIT_FRACTION: f64 = 0.2;
pub const MAX_SPLIT_FRACTION: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitFraction(f64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidSplitFraction;

impl SplitFraction {
    /// Clamp a finite number to a useful pane size; reject NaN and infinities.
    pub fn bounded(value: f64) -> Result<Self, InvalidSplitFraction> {
        if value.is_finite() {
            Ok(Self(value.clamp(MIN_SPLIT_FRACTION, MAX_SPLIT_FRACTION)))
        } else {
            Err(InvalidSplitFraction)
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }

    pub fn mirrored(self) -> Self {
        Self((1.0 - self.0).clamp(MIN_SPLIT_FRACTION, MAX_SPLIT_FRACTION))
    }
}

impl Default for SplitFraction {
    fn default() -> Self {
        Self(0.5)
    }
}

impl FromStr for SplitFraction {
    type Err = InvalidSplitFraction;

    /// Parse a locale-independent supplied decimal or exponent, not a percent.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let value = input.trim().parse().map_err(|_| InvalidSplitFraction)?;
        Self::bounded(value)
    }
}

/// Split drawable space without integer rounding. An invalid gap or one that
/// leaves no room for both panes is rejected; a zero gap is allowed.
pub fn horizontal_split(
    viewport: Frame,
    gap: f64,
    fraction: SplitFraction,
) -> Option<[Frame; 2]> {
    let width = viewport.width();
    if !gap.is_finite() || gap < 0.0 || gap >= width {
        return None;
    }
    let divider = viewport.left + (width - gap) * fraction.get();
    let far_edge = divider + gap;
    // Do not claim a positive requested gap that rounding made disappear.
    if gap > 0.0 && far_edge <= divider {
        return None;
    }
    Some([
        Frame::from_edges(viewport.left, viewport.top, divider, viewport.bottom)?,
        Frame::from_edges(far_edge, viewport.top, viewport.right, viewport.bottom)?,
    ])
}
