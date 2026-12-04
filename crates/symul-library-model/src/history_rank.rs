//! A bounded history search over caller-supplied records.

use std::cmp::Ordering;

pub const MAX_RETURNED_VISITS: usize = 128;
const FADE_UNIT_MS: u128 = 6 * 60 * 60 * 1_000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct VisitId(pub u64);

#[derive(Clone, Copy, Debug)]
pub struct SearchVisit<'a> {
    pub id: VisitId,
    /// Address already prepared for search by the caller. This module does not parse URLs.
    pub search_address: &'a str,
    pub title: &'a str,
    pub observations: u32,
    pub last_seen_ms: u64,
}

#[derive(Clone, Copy)]
struct Candidate {
    id: VisitId,
    starts_address: bool,
    weight: u128,
    age_denominator: u128,
    effective_seen_ms: u64,
}

impl Candidate {
    fn best_first(&self, other: &Self) -> Ordering {
        other
            .starts_address
            .cmp(&self.starts_address)
            .then_with(|| {
                (other.weight * self.age_denominator).cmp(&(self.weight * other.age_denominator))
            })
            .then_with(|| other.effective_seen_ms.cmp(&self.effective_seen_ms))
            .then_with(|| self.id.cmp(&other.id))
    }
}

/// Searches literal text (not a pattern) after lowercasing. Address prefixes
/// rank ahead of other matches; recent and repeated visits break that tier,
/// then recency and the stable ID break ties. Future dates are treated as now.
///
/// Only the best bounded shortlist is retained. If a caller supplies an ID
/// more than once, its best matching record is used and the ID is emitted once.
pub fn rank_visits(
    visits: &[SearchVisit<'_>],
    query: &str,
    now_ms: u64,
    limit: usize,
) -> Vec<VisitId> {
    let query = query.trim().to_lowercase();
    let limit = limit.min(MAX_RETURNED_VISITS);
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut best: Vec<Candidate> = Vec::with_capacity(limit);
    for visit in visits {
        let address = visit.search_address.to_lowercase();
        let starts_address = address.starts_with(&query);
        let matches = starts_address
            || address.contains(&query)
            || visit.title.to_lowercase().contains(&query);
        if !matches {
            continue;
        }

        let effective_seen_ms = visit.last_seen_ms.min(now_ms);
        let candidate = Candidate {
            id: visit.id,
            starts_address,
            weight: u128::from(visit.observations.max(1)),
            age_denominator: FADE_UNIT_MS + u128::from(now_ms - effective_seen_ms),
            effective_seen_ms,
        };

        if let Some(index) = best.iter().position(|row| row.id == candidate.id) {
            if candidate.best_first(&best[index]) != Ordering::Less {
                continue;
            }
            best.remove(index);
        }
        let index = best
            .binary_search_by(|row| row.best_first(&candidate))
            .unwrap_or_else(|index| index);
        if index < limit {
            if best.len() == limit {
                best.pop();
            }
            best.insert(index, candidate);
        }
    }
    best.into_iter().map(|candidate| candidate.id).collect()
}
