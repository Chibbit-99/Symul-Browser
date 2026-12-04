//! Scalar-safe source offsets used by the portable matcher.

pub(crate) fn prefix_units(text: &str, mut units: usize) -> &str {
    for (offset, ch) in text.char_indices() {
        let Some(left) = units.checked_sub(ch.len_utf16()) else {
            return &text[..offset];
        };
        units = left;
    }
    text
}

pub(crate) fn suffix_units(text: &str, mut units: usize) -> &str {
    let mut start = text.len();
    for (offset, ch) in text.char_indices().rev() {
        let Some(left) = units.checked_sub(ch.len_utf16()) else {
            break;
        };
        units = left;
        start = offset;
    }
    &text[start..]
}

// Lowercase search offsets refer to the transformed text. Map them back to
// source bytes so expansions (like İ -> i + combining dot) cannot shift or
// break a snippet. The contextual Greek sigma mapping has the same width
// as its non-contextual form, so per-scalar lowercase widths still align.
pub(crate) fn original_bounds(text: &str, first: usize, end: usize) -> Option<(usize, usize)> {
    if text.is_ascii() {
        return Some((first, end));
    }
    let mut lower_end = 0;
    let mut start = None;
    for (offset, ch) in text.char_indices() {
        lower_end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if start.is_none() && first < lower_end {
            start = Some(offset);
        }
        if end <= lower_end {
            return Some((start?, offset + ch.len_utf8()));
        }
    }
    None
}
