//! Offline inline-completion policy. The host supplies an eligible local label.
//! Not a candidate search, URL parser, renderer, or navigation command.

const TEXT_LIMIT: usize = 2_048;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

impl Selection {
    pub const fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            focus: at,
        }
    }

    const fn is_caret_at(self, at: usize) -> bool {
        self.anchor == at && self.focus == at
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressEditKind {
    /// A confirmed ordinary typing event, not inferred from the resulting text.
    KeyInsertion,
    Composition,
    Paste,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct AddressEdit<'a> {
    pub kind: AddressEditKind,
    pub before: &'a str,
    pub after: &'a str,
    pub previous_selection: Selection,
    pub selection: Selection,
    /// Revision of the focused address editor; advance it whenever the context changes.
    pub revision: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct InlineSuffix<'a> {
    suffix: &'a str,
    /// Selection offsets for the display formed from the typed text plus the suffix.
    select: Selection,
    typed: &'a str,
    revision: u64,
}

fn displayable(text: &str) -> bool {
    text.len() <= TEXT_LIMIT
        && text.chars().all(|ch| {
            !ch.is_control()
                && !matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

/// Supplies a suffix only for a literal new prefix typed at a verified end caret.
/// The host must not pass a speculative or remotely fetched candidate.
pub fn propose_inline_suffix<'a>(
    edit: AddressEdit<'a>,
    local_label: &'a str,
) -> Option<InlineSuffix<'a>> {
    if edit.kind != AddressEditKind::KeyInsertion
        || edit.revision == 0
        || edit.after.is_empty()
        || !displayable(edit.before)
        || !displayable(edit.after)
        || !displayable(local_label)
        || edit.after.trim() != edit.after
        || !edit
            .previous_selection
            .is_caret_at(edit.before.encode_utf16().count())
        || !edit
            .after
            .strip_prefix(edit.before)
            .is_some_and(|inserted| !inserted.is_empty())
    {
        return None;
    }
    let start = edit.after.encode_utf16().count();
    if !edit.selection.is_caret_at(start) {
        return None;
    }
    let suffix = local_label
        .strip_prefix(edit.after)
        .filter(|s| !s.is_empty())?;
    Some(InlineSuffix {
        suffix,
        select: Selection {
            anchor: start,
            focus: local_label.encode_utf16().count(),
        },
        typed: edit.after,
        revision: edit.revision,
    })
}

impl<'a> InlineSuffix<'a> {
    pub const fn suffix(&self) -> &'a str {
        self.suffix
    }

    pub const fn selection(&self) -> Selection {
        self.select
    }

    /// Consumes the proposal. Returns whether the editor may keep the displayed
    /// text on explicit acceptance. This does not submit the address.
    pub fn can_keep(self, revision: u64, display: &str, selection: Selection) -> bool {
        revision == self.revision
            && (selection == self.select
                || (selection.anchor == self.select.focus && selection.focus == self.select.anchor))
            && display.strip_prefix(self.typed) == Some(self.suffix)
    }
}
