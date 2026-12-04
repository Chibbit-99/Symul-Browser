//! A window may display this bounded, read-only snapshot on deliberate local access.
//! This model has no URL, action, clock, browser object, or storage. A page can
//! still put sensitive ordinary words in its title; this is not a semantic scrubber.

use std::{
    collections::VecDeque,
    net::{Ipv4Addr, Ipv6Addr},
};

pub const MAX_POSITIONS: usize = 50;
pub const MAX_ROWS: usize = 12;
pub const MAX_TITLE_BYTES: usize = 192;
pub const MAX_QUERY_BYTES: usize = 96;

#[derive(Debug, PartialEq, Eq)]
pub struct Visit {
    site: String,
    title: Option<String>,
}

impl Visit {
    /// Takes an already extracted canonical host, never a page address.
    /// Suspicious publisher-controlled titles fall back to site alone.
    pub fn new(site: &str, title: &str) -> Option<Self> {
        if !canonical_site(site) {
            return None;
        }
        Some(Self {
            site: site.to_owned(),
            title: safe_title(title).map(str::to_owned),
        })
    }

    pub fn site(&self) -> &str {
        &self.site
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidQuery;

/// Accumulates one complete, oldest-first scan. Ineligible positions still
/// count toward completeness; a malformed observation invalidates the scan.
#[derive(Default)]
pub struct Scan {
    count: usize,
    expected_total: Option<usize>,
    current_seen: bool,
    invalid: bool,
    prior: VecDeque<Visit>,
}

impl Scan {
    pub fn observe(
        &mut self,
        index: usize,
        total: usize,
        current: bool,
        eligible: Option<Visit>,
    ) -> Result<(), InvalidSnapshot> {
        if self.invalid
            || !(1..=MAX_POSITIONS).contains(&total)
            || index >= total
            || index != self.count
            || self
                .expected_total
                .is_some_and(|expected| expected != total)
            || current && self.current_seen
        {
            self.invalid = true;
            self.prior.clear();
            return Err(InvalidSnapshot);
        }

        self.count += 1;
        self.expected_total = Some(total);
        self.current_seen |= current;
        if !self.current_seen
            && let Some(visit) = eligible
        {
            if self.prior.len() == MAX_ROWS {
                let _ = self.prior.pop_front();
            }
            self.prior.push_back(visit);
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Snapshot, InvalidSnapshot> {
        if self.invalid || self.expected_total != Some(self.count) || !self.current_seen {
            return Err(InvalidSnapshot);
        }
        Ok(Snapshot {
            newest_first: self.prior.into_iter().rev().collect(),
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    newest_first: Vec<Visit>,
}

impl Snapshot {
    /// An empty query shows the bounded snapshot. Nonempty queries compare a
    /// literal lowercased substring against either displayed field, never both
    /// concatenated. No ranking, hidden fields, or reordering.
    pub fn filter(&self, query: &str) -> Result<Vec<&Visit>, InvalidQuery> {
        if query.len() > MAX_QUERY_BYTES || query.chars().any(unsafe_text_character) {
            return Err(InvalidQuery);
        }
        let query = query.trim().to_lowercase();
        Ok(self
            .newest_first
            .iter()
            .filter(|visit| {
                query.is_empty()
                    || visit.site.contains(&query)
                    || visit
                        .title()
                        .is_some_and(|title| title.to_lowercase().contains(&query))
            })
            .collect())
    }
}

fn canonical_site(site: &str) -> bool {
    if site.is_empty() || site.len() > 254 || !site.is_ascii() {
        return false;
    }
    if let Some(address) = site.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return address.parse::<Ipv6Addr>().is_ok_and(|parsed| {
            if parsed.to_ipv4_mapped().is_some() {
                let segments = parsed.segments();
                format!("::ffff:{:x}:{:x}", segments[6], segments[7]) == address
            } else {
                parsed.to_string() == address
            }
        });
    }
    let domain = site.strip_suffix('.').unwrap_or(site);
    if domain.rsplit('.').next().is_some_and(|label| {
        (!label.is_empty() && label.bytes().all(|byte| byte.is_ascii_digit()))
            || label
                .strip_prefix("0x")
                .is_some_and(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }) {
        return site
            .parse::<Ipv4Addr>()
            .is_ok_and(|address| address.to_string() == site);
    }
    !domain.is_empty()
        && domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

fn safe_title(title: &str) -> Option<&str> {
    if title.len() > MAX_TITLE_BYTES
        || title.chars().any(|ch| {
            unsafe_text_character(ch) || matches!(ch, '/' | '\\' | '@' | '?' | '#' | '=' | '%')
        })
        || title.match_indices(':').any(|(index, _)| {
            title[index + 1..]
                .chars()
                .next()
                .is_some_and(|ch| !ch.is_whitespace())
        })
        || title.split_whitespace().any(looks_like_dotted_address)
    {
        return None;
    }
    let title = title.trim();
    (!title.is_empty()).then_some(title)
}

fn looks_like_dotted_address(word: &str) -> bool {
    let word = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric());
    word.rsplit_once('.').is_some_and(|(left, suffix)| {
        !left.is_empty()
            && left
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
            && (suffix.len() >= 2 && suffix.bytes().all(|byte| byte.is_ascii_alphabetic())
                || suffix.bytes().all(|byte| byte.is_ascii_digit()) && left.contains('.'))
    })
}

fn unsafe_text_character(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
        )
}
