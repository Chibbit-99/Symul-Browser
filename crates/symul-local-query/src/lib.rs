#![forbid(unsafe_code)]

//! Bounded queries over strings that callers already have. No browser or storage access.

mod boundaries;
mod labels;
mod query;
mod text;

pub use labels::{Label, LabelHit, LabelMatches, MatchClass, rank_labels};
pub use query::Query;
pub use text::{Snippet, TextSearch, search_text};

pub const MAX_QUERY_UNITS: usize = 192;
pub const MAX_QUERY_TERMS: usize = 16;
pub const MAX_TEXT_UNITS: usize = 32_768;
pub const MAX_CONTEXT_UNITS: usize = 64;
pub const MAX_COUNTED_MATCHES: usize = 64;
pub const MAX_LABEL_ROWS: usize = 256;
pub const MAX_LABEL_UNITS: usize = 384;
pub const MAX_LABEL_RESULTS: usize = 24;
