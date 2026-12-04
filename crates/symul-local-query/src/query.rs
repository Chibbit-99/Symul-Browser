use crate::{MAX_QUERY_TERMS, MAX_QUERY_UNITS, boundaries::prefix_units};

/// Case-normalized query with collapsed whitespace. Not a locale collation key.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Query {
    phrase: String,
}

impl Query {
    /// Reject over-budget raw input instead of silently changing the typed query.
    pub fn new(input: &str) -> Option<Self> {
        if prefix_units(input, MAX_QUERY_UNITS).len() != input.len() {
            return None;
        }
        let mut normal = String::new();
        let mut words = input.split_whitespace();
        normal.push_str(words.next()?);
        for (index, word) in words.enumerate() {
            if index + 1 == MAX_QUERY_TERMS {
                return None;
            }
            normal.push(' ');
            normal.push_str(word);
        }
        Some(Self {
            phrase: normal.to_lowercase(),
        })
    }

    pub(crate) fn phrase(&self) -> &str {
        &self.phrase
    }

    pub(crate) fn words(&self) -> impl Iterator<Item = &str> {
        self.phrase.split(' ')
    }
}
