//! Window-local Reader taste and profile-owned defaults, without storage or rendering.

/// A generic text family choice, not a font name or path.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Typeface {
    #[default]
    SansSerif,
    Serif,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextSize {
    Reduced,
    #[default]
    Regular,
    Increased,
    Maximum,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineLength {
    Short,
    #[default]
    Regular,
    Long,
}

/// The user's actual preference; the automatic choice stays automatic.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PageColor {
    #[default]
    FollowWindow,
    Daylight,
    LowLight,
    WarmPaper,
}

/// The environment resolves this outside the Reader preference model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowContrast {
    Light,
    Dark,
}

/// What an eventual Reader can render, independent of how it draws it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolvedPageColor {
    Daylight,
    LowLight,
    WarmPaper,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReaderPreferences {
    pub typeface: Typeface,
    pub size: TextSize,
    pub line_length: LineLength,
    pub page_color: PageColor,
}

/// Omitted axes stay unchanged. This also lets a future caller layer partial,
/// already typed settings over the built-ins without bringing a format here.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReaderPatch {
    pub typeface: Option<Typeface>,
    pub size: Option<TextSize>,
    pub line_length: Option<LineLength>,
    pub page_color: Option<PageColor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReaderUpdate {
    Adjust(ReaderPatch),
    Reset,
}

impl ReaderPreferences {
    pub fn with_patch(self, patch: ReaderPatch) -> Self {
        Self {
            typeface: patch.typeface.unwrap_or(self.typeface),
            size: patch.size.unwrap_or(self.size),
            line_length: patch.line_length.unwrap_or(self.line_length),
            page_color: patch.page_color.unwrap_or(self.page_color),
        }
    }

    pub fn resolved_page_color(self, window: WindowContrast) -> ResolvedPageColor {
        match (self.page_color, window) {
            (PageColor::FollowWindow, WindowContrast::Light) | (PageColor::Daylight, _) => {
                ResolvedPageColor::Daylight
            }
            (PageColor::FollowWindow, WindowContrast::Dark) | (PageColor::LowLight, _) => {
                ResolvedPageColor::LowLight
            }
            (PageColor::WarmPaper, _) => ResolvedPageColor::WarmPaper,
        }
    }

    fn apply(&mut self, update: ReaderUpdate) -> bool {
        let next = match update {
            ReaderUpdate::Adjust(patch) => self.with_patch(patch),
            ReaderUpdate::Reset => Self::default(),
        };
        let changed = next != *self;
        *self = next;
        changed
    }
}

/// Own one of these per normal profile. Its snapshot is an inert typed value;
/// nothing here reads, writes, or migrates a profile.
#[derive(Debug, Default)]
pub struct ProfileReader {
    current: ReaderPreferences,
}

impl ProfileReader {
    pub fn from_snapshot(snapshot: ReaderPreferences) -> Self {
        Self { current: snapshot }
    }

    pub fn snapshot(&self) -> ReaderPreferences {
        self.current
    }

    /// Report a real change so callers do not have to act on no-op edits.
    pub fn apply(&mut self, update: ReaderUpdate) -> bool {
        self.current.apply(update)
    }

    /// A new private session copies the current choices once. Neither
    /// subsequent profile changes nor private changes flow across that boundary.
    pub fn open_private(&self) -> PrivateReader {
        PrivateReader {
            current: self.current,
        }
    }
}

/// A local copy for one private session. It holds no reference or write-back
/// path to the normal profile; closing it simply drops the value.
#[derive(Debug)]
pub struct PrivateReader {
    current: ReaderPreferences,
}

impl PrivateReader {
    pub fn preferences(&self) -> ReaderPreferences {
        self.current
    }

    /// Reset uses the built-ins for this session, not its original seed.
    pub fn apply(&mut self, update: ReaderUpdate) -> bool {
        self.current.apply(update)
    }
}
