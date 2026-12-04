//! Iterate page coverage without eagerly allocating a list of every page.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRange {
    pub from: u32,
    pub to: u32,
}

/// Merge adjacent or overlapping one-based ranges before yielding each page.
/// Ignore zero-based and reversed inputs. This performs no printing or I/O.
pub fn pages_in(ranges: &[PageRange]) -> impl Iterator<Item = u32> {
    let mut sorted: Vec<_> = ranges
        .iter()
        .copied()
        .filter(|range| range.from > 0 && range.from <= range.to)
        .collect();
    sorted.sort_unstable_by_key(|range| range.from);
    let mut merged: Vec<PageRange> = Vec::with_capacity(sorted.len());
    for range in sorted {
        if let Some(last) = merged
            .last_mut()
            .filter(|last| range.from <= last.to.saturating_add(1))
        {
            last.to = last.to.max(range.to);
        } else {
            merged.push(range);
        }
    }
    merged.into_iter().flat_map(|range| range.from..=range.to)
}
