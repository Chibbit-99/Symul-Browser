use crate::{
    MAX_CONTEXT_UNITS, MAX_COUNTED_MATCHES, MAX_TEXT_UNITS, Query,
    boundaries::{original_bounds, prefix_units, suffix_units},
};

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Snippet<'a> {
    pub before: &'a str,
    pub matched: &'a str,
    pub after: &'a str,
    pub before_clipped: bool,
    pub after_clipped: bool,
    pub matches: usize,
    pub count_capped: bool,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct TextSearch<'a> {
    pub first: Option<Snippet<'a>>,
    /// A negative result only covers the searched prefix if this is true.
    pub source_clipped: bool,
}

/// Find literal non-overlapping matches of the normalized phrase in a bounded
/// prefix. Source text is not whitespace-normalized. Offsets and slices refer
/// to the original value, even when lowercasing expands a character.
pub fn search_text<'a>(query: &Query, text: &'a str) -> TextSearch<'a> {
    let source = prefix_units(text, MAX_TEXT_UNITS);
    TextSearch {
        first: first_hit(query, source, text.len()),
        source_clipped: source.len() != text.len(),
    }
}

fn first_hit<'a>(query: &Query, source: &'a str, original_len: usize) -> Option<Snippet<'a>> {
    let lowercase = source.to_lowercase();
    let mut hits = lowercase.match_indices(query.phrase());
    let (first, matched) = hits.next()?;
    let (start, end) = original_bounds(source, first, first + matched.len())?;
    let count = 1 + hits.take(MAX_COUNTED_MATCHES).count();
    let before = suffix_units(&source[..start], MAX_CONTEXT_UNITS);
    let after = prefix_units(&source[end..], MAX_CONTEXT_UNITS);
    Some(Snippet {
        before,
        matched: &source[start..end],
        after,
        before_clipped: before.len() != start,
        after_clipped: end + after.len() != original_len,
        matches: count.min(MAX_COUNTED_MATCHES),
        count_capped: count > MAX_COUNTED_MATCHES,
    })
}
