//! In-memory, exact-host image-block decisions for top-level web pages.
//!
//! This model does not observe browser frames or enforce requests. A caller
//! must supply the actual top-level page address, not a resource or frame URL.
//! The URL parser canonicalizes domain case, IDNs and IP addresses; trailing
//! DNS dots are ignored. Scheme, port, path, query and fragment do not form
//! part of a rule. No parent-domain inheritance is performed.

use std::collections::HashSet;
use url::{Host, Url};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidTopLevel;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageDecision {
    Allow,
    Block,
}

/// A process-local collection of blocked top-level hosts. Empty means allow.
#[derive(Debug, Default)]
pub struct ImageRules {
    blocked_hosts: HashSet<String>,
}

impl ImageRules {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether a new rule was inserted. Invalid addresses do not
    /// alter the store; repeated additions of the same normalized host return
    /// `Ok(false)`.
    pub fn add(&mut self, top_level_url: &str) -> Result<bool, InvalidTopLevel> {
        Ok(self.blocked_hosts.insert(normalized_host(top_level_url)?))
    }

    /// Removes only the exact normalized host and reports whether it existed.
    pub fn remove(&mut self, top_level_url: &str) -> Result<bool, InvalidTopLevel> {
        Ok(self.blocked_hosts.remove(&normalized_host(top_level_url)?))
    }

    /// Missing or invalid top-level context never matches and defaults to
    /// allow. This is a model decision, not a browser enforcement guarantee.
    pub fn decision(&self, top_level_url: Option<&str>) -> ImageDecision {
        let matches = top_level_url
            .and_then(|raw| normalized_host(raw).ok())
            .is_some_and(|host| self.blocked_hosts.contains(&host));
        if matches {
            ImageDecision::Block
        } else {
            ImageDecision::Allow
        }
    }
}

fn normalized_host(raw: &str) -> Result<String, InvalidTopLevel> {
    // Refuse input that the URL parser would silently repair or trim.
    if raw.contains('\\') || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(InvalidTopLevel);
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err(InvalidTopLevel);
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(InvalidTopLevel);
    }
    if rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .is_empty()
    {
        return Err(InvalidTopLevel);
    }
    let url = Url::parse(raw).map_err(|_| InvalidTopLevel)?;
    match url.host().ok_or(InvalidTopLevel)? {
        Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.');
            if domain.is_empty() {
                Err(InvalidTopLevel)
            } else {
                Ok(domain.to_owned())
            }
        }
        Host::Ipv4(address) => Ok(address.to_string()),
        Host::Ipv6(address) => Ok(address.to_string()),
    }
}
