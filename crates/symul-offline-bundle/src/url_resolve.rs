//! Pure-Rust RFC 3986 HTTP/HTTPS URL normalization and relative resolution.
//! Performs no network resolution, DNS lookup, or filesystem access.

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct CanonicalUrl {
    scheme: String,
    authority: String,
    path: String,
    query: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedRef {
    Empty,
    SameDocumentFragment(String),
    Http(CanonicalUrl, Option<String>),
    DangerousScheme,
    DataUri,
    OtherScheme(String, String),
    Invalid,
}

fn is_ascii_tab_or_newline(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r')
}

fn trim_ascii_controls_and_space(input: &str) -> &str {
    input.trim_matches(|ch: char| ch.is_ascii() && (ch <= ' '))
}

fn strip_ascii_tabs_and_newlines(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if !matches!(ch, '\t' | '\n' | '\r') {
            out.push(ch);
        }
    }
    out
}

fn has_disallowed_url_chars(input: &str) -> bool {
    input.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

fn parse_authority(scheme: &str, raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('@') || has_disallowed_url_chars(raw) {
        return None;
    }
    let (host_part, port_part) = if let Some(rest) = raw.strip_prefix('[') {
        let close = rest.find(']')?;
        let ipv6 = &raw[..=close + 1];
        let after = &rest[close + 1..];
        if after.is_empty() {
            (ipv6, None)
        } else if let Some(port_str) = after.strip_prefix(':') {
            (ipv6, Some(port_str))
        } else {
            return None;
        }
    } else if let Some((host, port_str)) = raw.rsplit_once(':') {
        (host, Some(port_str))
    } else {
        (raw, None)
    };

    if host_part.is_empty() {
        return None;
    }
    let bad_host = host_part
        .bytes()
        .any(|b| matches!(b, b'/' | b'\\' | b'?' | b'#' | b':'));
    if !host_part.starts_with('[') && bad_host {
        return None;
    }

    let lower_host = host_part.to_ascii_lowercase();
    match port_part {
        None | Some("") => {
            if port_part == Some("") {
                return None;
            }
            Some(lower_host)
        }
        Some(port_str) => {
            if port_str.len() > 5 || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port = port_str.parse::<u16>().ok()?;
            if port == 0 {
                return None;
            }
            let http_default = scheme == "http" && port == 80;
            let https_default = scheme == "https" && port == 443;
            if http_default || https_default {
                Some(lower_host)
            } else {
                Some(format!("{lower_host}:{port}"))
            }
        }
    }
}

pub(crate) fn remove_dot_segments(path: &str) -> String {
    let mut input = path;
    let mut segments: Vec<&str> = Vec::new();
    let mut trailing_slash = false;

    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../") {
            input = rest;
        } else if let Some(rest) = input.strip_prefix("./") {
            input = rest;
        } else if let Some(rest) = input.strip_prefix("/./") {
            input = rest;
            if input.is_empty() {
                trailing_slash = true;
            }
        } else if input == "/." {
            trailing_slash = true;
            break;
        } else if let Some(rest) = input.strip_prefix("/../") {
            segments.pop();
            input = rest;
            if input.is_empty() {
                trailing_slash = true;
            }
        } else if input == "/.." {
            segments.pop();
            trailing_slash = true;
            break;
        } else if input == "." || input == ".." {
            break;
        } else {
            let trimmed = input.strip_prefix('/').unwrap_or(input);
            match trimmed.find('/') {
                Some(idx) => {
                    segments.push(&trimmed[..idx]);
                    input = &trimmed[idx..];
                }
                None => {
                    if trimmed.is_empty() {
                        trailing_slash = true;
                    } else {
                        segments.push(trimmed);
                        trailing_slash = false;
                    }
                    break;
                }
            }
        }
    }

    if segments.is_empty() {
        return String::from("/");
    }
    let mut out = String::with_capacity(path.len() + 1);
    for seg in segments {
        out.push('/');
        out.push_str(seg);
    }
    if trailing_slash {
        out.push('/');
    }
    out
}

fn split_fragment(input: &str) -> (&str, Option<String>) {
    match input.split_once('#') {
        Some((before, frag)) => (before, Some(frag.to_owned())),
        None => (input, None),
    }
}

fn split_query(input: &str) -> (&str, Option<String>) {
    match input.split_once('?') {
        Some((before, query)) => (before, Some(query.to_owned())),
        None => (input, None),
    }
}

fn extract_scheme(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let first = *bytes.first()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    for (idx, &b) in bytes.iter().enumerate().skip(1) {
        if b == b':' {
            return Some((&input[..idx], &input[idx + 1..]));
        }
        if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
            return None;
        }
    }
    None
}

impl CanonicalUrl {
    pub(crate) fn parse_no_fragment(raw: &str) -> Option<Self> {
        let trimmed = trim_ascii_controls_and_space(raw);
        if trimmed.bytes().any(is_ascii_tab_or_newline) {
            return None;
        }
        let (url, fragment) = Self::parse_with_fragment(trimmed)?;
        if fragment.is_some() {
            return None;
        }
        Some(url)
    }

    pub(crate) fn parse_document_url(raw: &str) -> Option<Self> {
        let trimmed = trim_ascii_controls_and_space(raw);
        if trimmed.bytes().any(is_ascii_tab_or_newline) {
            return None;
        }
        let (url, _) = Self::parse_with_fragment(trimmed)?;
        Some(url)
    }

    fn parse_with_fragment(cleaned: &str) -> Option<(Self, Option<String>)> {
        if has_disallowed_url_chars(cleaned) {
            return None;
        }
        let (scheme_raw, after_colon) = extract_scheme(cleaned)?;
        let scheme = scheme_raw.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let after_slashes = after_colon.strip_prefix("//")?;
        let (without_frag, fragment) = split_fragment(after_slashes);
        let (without_query, query) = split_query(without_frag);
        let (authority_raw, path_raw) = match without_query.find('/') {
            Some(slash) => (&without_query[..slash], &without_query[slash..]),
            None => (without_query, "/"),
        };
        let authority = parse_authority(&scheme, authority_raw)?;
        let path = remove_dot_segments(path_raw);
        let canonical = Self {
            scheme,
            authority,
            path,
            query,
        };
        Some((canonical, fragment))
    }

    pub(crate) fn as_string_with_fragment(&self, fragment: Option<&str>) -> String {
        let mut out = format!("{}://{}{}", self.scheme, self.authority, self.path);
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        if let Some(frag) = fragment {
            out.push('#');
            out.push_str(frag);
        }
        out
    }

    pub(crate) fn as_string(&self) -> String {
        self.as_string_with_fragment(None)
    }
}

fn encode_spaces_in_ref(input: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == ' ' {
            out.push_str("%20");
        } else if ch.is_ascii_control() {
            return None;
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

pub(crate) fn resolve_reference(base: &CanonicalUrl, raw: &str) -> ResolvedRef {
    let trimmed = trim_ascii_controls_and_space(raw);
    if trimmed.is_empty() {
        return ResolvedRef::Empty;
    }
    let stripped = strip_ascii_tabs_and_newlines(trimmed);
    if stripped.is_empty() {
        return ResolvedRef::Empty;
    }
    if stripped.starts_with('#') {
        return ResolvedRef::SameDocumentFragment(stripped);
    }

    if let Some((scheme_raw, _)) = extract_scheme(&stripped) {
        let scheme = scheme_raw.to_ascii_lowercase();
        return match scheme.as_str() {
            "javascript" | "vbscript" => ResolvedRef::DangerousScheme,
            "data" => ResolvedRef::DataUri,
            "http" | "https" => {
                let Some(encoded) = encode_spaces_in_ref(&stripped) else {
                    return ResolvedRef::Invalid;
                };
                match CanonicalUrl::parse_with_fragment(&encoded) {
                    Some((url, fragment)) => ResolvedRef::Http(url, fragment),
                    None => ResolvedRef::Invalid,
                }
            }
            _ => {
                if stripped.chars().any(char::is_control) {
                    ResolvedRef::Invalid
                } else {
                    ResolvedRef::OtherScheme(scheme, stripped)
                }
            }
        };
    }

    let Some(encoded) = encode_spaces_in_ref(&stripped) else {
        return ResolvedRef::Invalid;
    };

    if encoded.starts_with("//") {
        let inherited = format!("{}:{encoded}", base.scheme);
        return match CanonicalUrl::parse_with_fragment(&inherited) {
            Some((url, fragment)) => ResolvedRef::Http(url, fragment),
            None => ResolvedRef::Invalid,
        };
    }

    let (without_frag, fragment) = split_fragment(&encoded);
    let (path_ref, new_query) = split_query(without_frag);

    let (path, query) = if path_ref.is_empty() {
        let merged_query = new_query.or_else(|| base.query.clone());
        (base.path.clone(), merged_query)
    } else if path_ref.starts_with('/') {
        (remove_dot_segments(path_ref), new_query)
    } else {
        let slash = base.path.rfind('/').unwrap_or(0);
        let mut combined = String::with_capacity(slash + 1 + path_ref.len());
        combined.push_str(&base.path[..=slash]);
        combined.push_str(path_ref);
        (remove_dot_segments(&combined), new_query)
    };

    let url = CanonicalUrl {
        scheme: base.scheme.clone(),
        authority: base.authority.clone(),
        path,
        query,
    };
    ResolvedRef::Http(url, fragment)
}
