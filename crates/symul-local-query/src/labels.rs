use std::collections::HashSet;

use crate::boundaries::prefix_units;
use crate::{MAX_LABEL_RESULTS, MAX_LABEL_ROWS, MAX_LABEL_UNITS, Query};

/// Opaque identity and one already available display label.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Label<'a> {
    pub id: u64,
    pub text: &'a str,
}

/// Earlier variants rank first. Equal ranks retain the caller's input order.
#[derive(Debug, Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum MatchClass {
    Exact,
    Prefix,
    Terms,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct LabelHit {
    pub id: u64,
    pub class: MatchClass,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct LabelMatches {
    pub hits: Vec<LabelHit>,
    pub examined: usize,
    pub skipped_oversize: usize,
    pub rows_clipped: bool,
    pub results_clipped: bool,
}

/// Keep only the best bounded set of matches. Check each opaque ID at most
/// once, even if the initial label is oversized or does not match.
pub fn rank_labels(query: &Query, rows: &[Label<'_>], limit: usize) -> LabelMatches {
    let limit = limit.min(MAX_LABEL_RESULTS);
    let examined = rows.len().min(MAX_LABEL_ROWS);
    let mut ranking: Vec<LabelHit> = Vec::with_capacity(limit);
    let mut seen = HashSet::with_capacity(examined);
    let mut skipped_oversize = 0;
    let mut results_clipped = false;

    for row in &rows[..examined] {
        if !seen.insert(row.id) {
            continue;
        }
        if prefix_units(row.text, MAX_LABEL_UNITS).len() != row.text.len() {
            skipped_oversize += 1;
            continue;
        }

        let normal = row
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let Some(class) = classify(query, &normal) else {
            continue;
        };

        let at = ranking.partition_point(|hit| hit.class <= class);
        if ranking.len() == limit {
            results_clipped = true;
            if at == limit {
                continue;
            }
            ranking.pop();
        }
        ranking.insert(at, LabelHit { id: row.id, class });
    }

    LabelMatches {
        hits: ranking,
        examined,
        skipped_oversize,
        rows_clipped: rows.len() > examined,
        results_clipped,
    }
}

fn classify(query: &Query, normal: &str) -> Option<MatchClass> {
    if normal == query.phrase() {
        Some(MatchClass::Exact)
    } else if normal.starts_with(query.phrase()) {
        Some(MatchClass::Prefix)
    } else if query.words().all(|word| normal.contains(word)) {
        Some(MatchClass::Terms)
    } else {
        None
    }
}
