//! HTML5 and SVG tokenizer, `<base>` resolver, active-script stripper, and
//! subresource reference rewriter.

use super::css;
use super::url_resolve::{CanonicalUrl, ResolvedRef, resolve_reference};
use super::{BundleError, Bundler, CssOrigin, ENTRY_FILE_NAME};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkupMode {
    Html,
    SvgXml,
}

struct ParsedAttr {
    name: String,
    raw_token: String,
    value: Option<String>,
}

struct ParsedStartTag {
    raw_name: String,
    lower_name: String,
    attrs: Vec<ParsedAttr>,
    self_closing: bool,
    end_pos: usize,
}

fn is_tag_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic()
}

fn is_tag_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | ':' | '_')
}

fn is_attr_name_char(ch: char) -> bool {
    let punct = matches!(ch, '"' | '\'' | '>' | '/' | '=');
    !ch.is_ascii_whitespace() && !ch.is_control() && !punct
}

fn is_raw_close_boundary(ch: Option<char>) -> bool {
    match ch {
        Some(c) => c.is_ascii_whitespace() || c == '>' || c == '/',
        None => false,
    }
}

pub(crate) fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while pos < input.len() {
        let rest = &input[pos..];
        let Some(amp_rel) = rest.find('&') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..amp_rel]);
        let amp_pos = pos + amp_rel;
        if let Some((decoded, next_pos)) = decode_one_entity(input, amp_pos) {
            out.push(decoded);
            pos = next_pos;
        } else {
            out.push('&');
            pos = amp_pos + 1;
        }
    }
    out
}

fn decode_one_entity(input: &str, amp_pos: usize) -> Option<(char, usize)> {
    let after = &input[amp_pos + 1..];
    if let Some(num_part) = after.strip_prefix('#') {
        let (is_hex, digits_str, prefix_len) = match num_part.strip_prefix(['x', 'X']) {
            Some(h) => (true, h, 3),
            None => (false, num_part, 2),
        };
        let radix = if is_hex { 16 } else { 10 };
        let mut count = 0;
        let mut value: u32 = 0;
        for ch in digits_str.chars() {
            let Some(d) = ch.to_digit(radix) else {
                break;
            };
            value = value.saturating_mul(radix).saturating_add(d);
            count += ch.len_utf8();
        }
        if count == 0 {
            return None;
        }
        let mut next = amp_pos + prefix_len + count;
        if input[next..].starts_with(';') {
            next += 1;
        }
        let ch = char::from_u32(value)
            .filter(|&c| c != '\0')
            .unwrap_or('\u{fffd}');
        return Some((ch, next));
    }

    let semi_rel = after.bytes().take(16).position(|b| b == b';')?;
    let name = &after[..semi_rel];
    let next = amp_pos + 1 + semi_rel + 1;
    let mapped = match name {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        _ if name.eq_ignore_ascii_case("colon") => ':',
        _ if name.eq_ignore_ascii_case("tab") => '\t',
        _ if name.eq_ignore_ascii_case("newline") => '\n',
        _ if name.eq_ignore_ascii_case("sol") => '/',
        _ if name.eq_ignore_ascii_case("bsol") => '\\',
        _ if name.eq_ignore_ascii_case("lpar") => '(',
        _ if name.eq_ignore_ascii_case("rpar") => ')',
        _ if name.eq_ignore_ascii_case("equals") => '=',
        _ if name.eq_ignore_ascii_case("quest") => '?',
        _ if name.eq_ignore_ascii_case("num") => '#',
        _ if name.eq_ignore_ascii_case("nbsp") => '\u{a0}',
        _ => return None,
    };
    Some((mapped, next))
}

fn escape_double_quoted_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn skip_html_comment(input: &str, start: usize) -> usize {
    let after = start + 4;
    if input[after..].starts_with('>') {
        return after + 1;
    }
    if input[after..].starts_with("->") {
        return after + 2;
    }
    match input[after..].find("-->") {
        Some(rel) => after + rel + 3,
        None => input.len(),
    }
}

fn skip_cdata_or_declaration(input: &str, start: usize) -> usize {
    let rest = &input[start..];
    if let Some(after_cdata) = rest.strip_prefix("<![CDATA[") {
        return match after_cdata.find("]]>") {
            Some(rel) => start + 9 + rel + 3,
            None => input.len(),
        };
    }
    match rest.find('>') {
        Some(rel) => start + rel + 1,
        None => input.len(),
    }
}

fn skip_processing_instruction(input: &str, start: usize) -> usize {
    let rest = &input[start + 2..];
    if let Some(rel) = rest.find("?>") {
        start + 2 + rel + 2
    } else if let Some(rel) = rest.find('>') {
        start + 2 + rel + 1
    } else {
        input.len()
    }
}

fn parse_end_tag(input: &str, start: usize) -> Option<(String, String, usize)> {
    let rest = input.get(start + 2..)?;
    let first = rest.chars().next()?;
    if !is_tag_name_start(first) {
        return None;
    }
    let mut name_len = 0;
    for ch in rest.chars() {
        if is_tag_name_char(ch) {
            name_len += ch.len_utf8();
        } else {
            break;
        }
    }
    let raw_name = &rest[..name_len];
    let after_name = start + 2 + name_len;
    let mut pos = after_name;
    let mut quote: Option<char> = None;
    while pos < input.len() {
        let ch = input[pos..].chars().next()?;
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            pos += ch.len_utf8();
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            pos += 1;
        } else if ch == '>' {
            return Some((raw_name.to_owned(), raw_name.to_ascii_lowercase(), pos + 1));
        } else {
            pos += ch.len_utf8();
        }
    }
    None
}

fn parse_start_tag(input: &str, start: usize) -> Option<ParsedStartTag> {
    let rest = input.get(start + 1..)?;
    let first = rest.chars().next()?;
    if !is_tag_name_start(first) {
        return None;
    }
    let mut name_len = 0;
    for ch in rest.chars() {
        if is_tag_name_char(ch) {
            name_len += ch.len_utf8();
        } else {
            break;
        }
    }
    let raw_name = rest[..name_len].to_owned();
    let lower_name = raw_name.to_ascii_lowercase();
    let mut pos = start + 1 + name_len;
    let mut attrs = Vec::new();
    let mut self_closing = false;

    while pos < input.len() {
        while let Some(ch) = input[pos..].chars().next() {
            if ch.is_ascii_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if pos >= input.len() {
            return None;
        }
        if input[pos..].starts_with("/>") {
            self_closing = true;
            return Some(ParsedStartTag {
                raw_name,
                lower_name,
                attrs,
                self_closing,
                end_pos: pos + 2,
            });
        }
        if input[pos..].starts_with('>') {
            return Some(ParsedStartTag {
                raw_name,
                lower_name,
                attrs,
                self_closing,
                end_pos: pos + 1,
            });
        }
        if input[pos..].starts_with('/') {
            pos += 1;
            continue;
        }

        let attr_start = pos;
        while let Some(ch) = input[pos..].chars().next() {
            if is_attr_name_char(ch) {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if pos == attr_start {
            let ch = input[pos..].chars().next()?;
            pos += ch.len_utf8();
            continue;
        }
        let attr_name = input[attr_start..pos].to_owned();

        let mut ws_pos = pos;
        while let Some(ch) = input[ws_pos..].chars().next() {
            if ch.is_ascii_whitespace() {
                ws_pos += ch.len_utf8();
            } else {
                break;
            }
        }

        if input[ws_pos..].starts_with('=') {
            pos = ws_pos + 1;
            while let Some(ch) = input[pos..].chars().next() {
                if ch.is_ascii_whitespace() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if pos >= input.len() {
                return None;
            }
            let next_ch = input[pos..].chars().next()?;
            let val = if next_ch == '"' || next_ch == '\'' {
                pos += 1;
                let val_start = pos;
                let close_rel = input[pos..].find(next_ch)?;
                pos += close_rel;
                let extracted = input[val_start..pos].to_owned();
                pos += 1;
                extracted
            } else {
                let val_start = pos;
                while let Some(ch) = input[pos..].chars().next() {
                    if ch.is_ascii_whitespace() || ch == '>' {
                        break;
                    }
                    if ch == '/' && input[pos..].starts_with("/>") {
                        break;
                    }
                    pos += ch.len_utf8();
                }
                input[val_start..pos].to_owned()
            };
            let raw_token = input[attr_start..pos].to_owned();
            attrs.push(ParsedAttr {
                name: attr_name,
                raw_token,
                value: Some(val),
            });
        } else {
            let raw_token = input[attr_start..pos].to_owned();
            attrs.push(ParsedAttr {
                name: attr_name,
                raw_token,
                value: None,
            });
        }
    }
    None
}

/// HTML5 §13.2.5.4 script data / escaped / double-escaped scanner.
fn find_script_close(input: &str, body_start: usize) -> usize {
    let mut pos = body_start;
    let mut escaped = false;
    let mut double_escaped = false;

    while pos < input.len() {
        let rest = &input[pos..];
        if !escaped && rest.starts_with("<!--") {
            escaped = true;
            pos += 4;
            continue;
        }
        if escaped && rest.starts_with("-->") {
            escaped = false;
            double_escaped = false;
            pos += 3;
            continue;
        }
        let starts_script = rest.len() >= 7 && rest[..7].eq_ignore_ascii_case("<script");
        if escaped && !double_escaped && starts_script {
            let boundary = rest[7..].chars().next();
            if is_raw_close_boundary(boundary) {
                double_escaped = true;
                pos += 7;
                continue;
            }
        }
        if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case("</script") {
            let boundary = rest[8..].chars().next();
            if is_raw_close_boundary(boundary) {
                if double_escaped {
                    double_escaped = false;
                    pos += 8;
                    continue;
                }
                return match rest[8..].find('>') {
                    Some(rel) => pos + 8 + rel + 1,
                    None => input.len(),
                };
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        pos += ch.len_utf8();
    }
    input.len()
}

/// Finds raw-text / RCDATA closing tag (`</style`, `</title`, `</textarea`).
/// Returns `(body_end, after_close_tag)`.
fn find_rawtext_close(input: &str, body_start: usize, lower_tag: &str) -> (usize, usize) {
    let pat_len = 2 + lower_tag.len();
    let mut pos = body_start;
    while pos < input.len() {
        let rest = &input[pos..];
        if rest.starts_with("</")
            && rest.len() >= pat_len
            && rest[2..pat_len].eq_ignore_ascii_case(lower_tag)
            && is_raw_close_boundary(rest[pat_len..].chars().next())
        {
            let after_close = match rest[pat_len..].find('>') {
                Some(rel) => pos + pat_len + rel + 1,
                None => input.len(),
            };
            return (pos, after_close);
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        pos += ch.len_utf8();
    }
    (input.len(), input.len())
}

fn skip_stripped_element_subtree(input: &str, body_start: usize, target_lower: &str) -> usize {
    let mut depth: usize = 1;
    let mut pos = body_start;
    while pos < input.len() {
        let rest = &input[pos..];
        let Some(lt_rel) = rest.find('<') else {
            return input.len();
        };
        pos += lt_rel;
        let at_lt = &input[pos..];
        if at_lt.starts_with("<!--") {
            pos = skip_html_comment(input, pos);
        } else if at_lt.starts_with("<!") {
            pos = skip_cdata_or_declaration(input, pos);
        } else if at_lt.starts_with("<?") {
            pos = skip_processing_instruction(input, pos);
        } else if at_lt.starts_with("</") {
            if let Some((_, close_lower, next_pos)) = parse_end_tag(input, pos) {
                pos = next_pos;
                if close_lower == target_lower {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return pos;
                    }
                }
            } else {
                pos += 2;
            }
        } else if let Some(tag) = parse_start_tag(input, pos) {
            pos = tag.end_pos;
            if tag.lower_name == "script" {
                pos = find_script_close(input, pos);
            } else if matches!(tag.lower_name.as_str(), "style" | "title" | "textarea") {
                let (_, next_pos) = find_rawtext_close(input, pos, &tag.lower_name);
                pos = next_pos;
            } else if tag.lower_name == target_lower && !tag.self_closing {
                depth += 1;
            }
        } else {
            pos += 1;
        }
    }
    input.len()
}

fn detect_effective_base_url(html: &str, document_url: &CanonicalUrl) -> CanonicalUrl {
    let mut pos = 0;
    let mut template_depth: usize = 0;
    while pos < html.len() {
        let Some(lt_rel) = html[pos..].find('<') else {
            break;
        };
        pos += lt_rel;
        let rest = &html[pos..];
        if rest.starts_with("<!--") {
            pos = skip_html_comment(html, pos);
        } else if rest.starts_with("<!") {
            pos = skip_cdata_or_declaration(html, pos);
        } else if rest.starts_with("<?") {
            pos = skip_processing_instruction(html, pos);
        } else if rest.starts_with("</") {
            if let Some((_, close_lower, next_pos)) = parse_end_tag(html, pos) {
                if close_lower == "template" {
                    template_depth = template_depth.saturating_sub(1);
                }
                pos = next_pos;
            } else {
                pos += 2;
            }
        } else if let Some(tag) = parse_start_tag(html, pos) {
            pos = tag.end_pos;
            match tag.lower_name.as_str() {
                "script" => pos = find_script_close(html, pos),
                "style" | "title" | "textarea" => {
                    let (_, next_pos) = find_rawtext_close(html, pos, &tag.lower_name);
                    pos = next_pos;
                }
                "template" if !tag.self_closing => {
                    template_depth += 1;
                }
                "base" if template_depth == 0 => {
                    let href_attr = tag
                        .attrs
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case("href"));
                    if let Some(attr) = href_attr {
                        let raw_val = attr.value.as_deref().unwrap_or("");
                        let decoded = decode_html_entities(raw_val);
                        let resolved = resolve_reference(document_url, &decoded);
                        if let ResolvedRef::Http(url, _) = resolved {
                            return url;
                        }
                        return document_url.clone();
                    }
                }
                _ => {}
            }
        } else {
            pos += 1;
        }
    }
    document_url.clone()
}

fn rewrite_srcset(
    raw_srcset: &str,
    base: &CanonicalUrl,
    origin: CssOrigin,
    bundler: &mut Bundler<'_>,
) -> Result<Option<String>, BundleError> {
    let mut pos = 0;
    let bytes = raw_srcset.as_bytes();
    let mut rewritten_candidates = Vec::new();

    while pos < raw_srcset.len() {
        while pos < raw_srcset.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b',') {
            pos += 1;
        }
        if pos >= raw_srcset.len() {
            break;
        }
        let url_start = pos;
        while pos < raw_srcset.len() && !bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let mut url_token = &raw_srcset[url_start..pos];
        let mut descriptor = "";
        if let Some(stripped) = url_token.strip_suffix(',') {
            url_token = stripped;
        } else {
            let desc_start = pos;
            let mut paren_depth: usize = 0;
            while pos < raw_srcset.len() {
                let b = bytes[pos];
                if b == b'(' {
                    paren_depth += 1;
                    pos += 1;
                } else if b == b')' {
                    paren_depth = paren_depth.saturating_sub(1);
                    pos += 1;
                } else if b == b',' && paren_depth == 0 {
                    break;
                } else {
                    pos += 1;
                }
            }
            descriptor = raw_srcset[desc_start..pos].trim();
            if pos < raw_srcset.len() && bytes[pos] == b',' {
                pos += 1;
            }
        }

        if url_token.is_empty() {
            continue;
        }
        if let Some(local_rel) = bundler.resolve_subresource(base, url_token, origin, false)? {
            if descriptor.is_empty() {
                rewritten_candidates.push(local_rel);
            } else {
                rewritten_candidates.push(format!("{local_rel} {descriptor}"));
            }
        }
    }

    if rewritten_candidates.is_empty() {
        Ok(None)
    } else {
        Ok(Some(rewritten_candidates.join(", ")))
    }
}

fn rewrite_hyperlink_href(
    base: &CanonicalUrl,
    document_url: &CanonicalUrl,
    decoded_href: &str,
    bundler: &mut Bundler<'_>,
) -> Option<String> {
    match resolve_reference(base, decoded_href) {
        ResolvedRef::Empty => Some(String::new()),
        ResolvedRef::SameDocumentFragment(frag) => Some(frag),
        ResolvedRef::Http(url, fragment) => {
            if &url == document_url {
                return match fragment {
                    Some(frag) => Some(format!("#{frag}")),
                    None => Some(ENTRY_FILE_NAME.to_owned()),
                };
            }
            Some(url.as_string_with_fragment(fragment.as_deref()))
        }
        ResolvedRef::OtherScheme(scheme, raw) => {
            if matches!(scheme.as_str(), "mailto" | "tel") {
                Some(raw)
            } else {
                bundler.report.neutralized_urls += 1;
                None
            }
        }
        ResolvedRef::DangerousScheme | ResolvedRef::DataUri | ResolvedRef::Invalid => {
            bundler.report.neutralized_urls += 1;
            None
        }
    }
}

fn is_stripped_link_attr(lower: &str) -> bool {
    matches!(lower, "integrity" | "crossorigin" | "ping")
        || matches!(lower, "imagesrcset" | "imagesizes")
}

fn is_smil_tag(lower: &str) -> bool {
    matches!(
        lower,
        "set" | "animate" | "animatetransform" | "animatemotion"
    )
}

fn emit_link_tag(
    tag: &ParsedStartTag,
    base: &CanonicalUrl,
    origin: CssOrigin,
    bundler: &mut Bundler<'_>,
) -> Result<Option<String>, BundleError> {
    let rel_raw = tag
        .attrs
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("rel"))
        .and_then(|a| a.value.as_deref())
        .unwrap_or("");
    let rel_decoded = decode_html_entities(rel_raw);
    let mut is_stylesheet = false;
    let mut is_icon = false;
    for token in rel_decoded.split_ascii_whitespace() {
        let is_touch = token.eq_ignore_ascii_case("apple-touch-icon");
        if token.eq_ignore_ascii_case("stylesheet") {
            is_stylesheet = true;
        } else if token.eq_ignore_ascii_case("icon") || is_touch {
            is_icon = true;
        }
    }

    if !is_stylesheet && !is_icon {
        bundler.report.omitted_unbundled_references += 1;
        return Ok(None);
    }

    let Some(href_raw) = tag
        .attrs
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("href"))
        .and_then(|a| a.value.as_deref())
    else {
        bundler.report.omitted_unbundled_references += 1;
        return Ok(None);
    };
    let href_decoded = decode_html_entities(href_raw);
    let resolved = if is_stylesheet {
        bundler.resolve_stylesheet(base, &href_decoded, origin)?
    } else {
        bundler.resolve_subresource(base, &href_decoded, origin, false)?
    };
    let Some(local_rel) = resolved else {
        return Ok(None);
    };

    let mut out = String::from("<");
    out.push_str(&tag.raw_name);
    let mut wrote_href = false;
    for attr in &tag.attrs {
        let lower = attr.name.to_ascii_lowercase();
        if lower.starts_with("on") || lower == "srcdoc" {
            bundler.report.stripped_event_attributes += 1;
            continue;
        }
        if is_stripped_link_attr(&lower) {
            continue;
        }
        if lower == "href" {
            if !wrote_href {
                let escaped = escape_double_quoted_attr(&local_rel);
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escaped);
                out.push('"');
                wrote_href = true;
            }
            continue;
        }
        out.push(' ');
        out.push_str(&attr.raw_token);
    }
    if tag.self_closing {
        out.push_str(" />");
    } else {
        out.push('>');
    }
    Ok(Some(out))
}

fn emit_sanitized_start_tag(
    tag: &ParsedStartTag,
    base: &CanonicalUrl,
    origin: CssOrigin,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    let mut out = String::from("<");
    out.push_str(&tag.raw_name);

    let is_anchor = matches!(tag.lower_name.as_str(), "a" | "area");
    let is_form = tag.lower_name == "form";
    let is_smil = is_smil_tag(&tag.lower_name);

    for attr in &tag.attrs {
        let lower = attr.name.to_ascii_lowercase();
        if lower.starts_with("on") || lower == "srcdoc" {
            bundler.report.stripped_event_attributes += 1;
            continue;
        }
        if lower == "ping" || lower == "formaction" || (is_form && lower == "action") {
            bundler.report.neutralized_urls += 1;
            continue;
        }
        if matches!(lower.as_str(), "integrity" | "crossorigin") {
            continue;
        }

        if lower == "style" {
            if let Some(raw_val) = &attr.value {
                let decoded = decode_html_entities(raw_val);
                let rewritten = css::rewrite_inline_declarations(&decoded, base, origin, bundler)?;
                let escaped = escape_double_quoted_attr(&rewritten);
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escaped);
                out.push('"');
            }
            continue;
        }

        if matches!(lower.as_str(), "src" | "poster" | "data") {
            let raw_val = attr.value.as_deref().unwrap_or("");
            let decoded = decode_html_entities(raw_val);
            if let Some(local_rel) = bundler.resolve_subresource(base, &decoded, origin, false)? {
                let escaped = escape_double_quoted_attr(&local_rel);
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escaped);
                out.push('"');
            }
            continue;
        }

        if matches!(lower.as_str(), "srcset" | "imagesrcset") {
            let raw_val = attr.value.as_deref().unwrap_or("");
            let decoded = decode_html_entities(raw_val);
            if let Some(rewritten) = rewrite_srcset(&decoded, base, origin, bundler)? {
                let escaped = escape_double_quoted_attr(&rewritten);
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escaped);
                out.push('"');
            }
            continue;
        }

        if matches!(lower.as_str(), "href" | "xlink:href") {
            let raw_val = attr.value.as_deref().unwrap_or("");
            let decoded = decode_html_entities(raw_val);
            let doc_url = bundler.document_url.clone();
            let replacement = if is_anchor {
                rewrite_hyperlink_href(base, &doc_url, &decoded, bundler)
            } else {
                bundler.resolve_subresource(base, &decoded, origin, true)?
            };
            if let Some(val) = replacement {
                let escaped = escape_double_quoted_attr(&val);
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escaped);
                out.push('"');
            }
            continue;
        }

        if is_smil && matches!(lower.as_str(), "to" | "from" | "values" | "by") {
            let raw_val = attr.value.as_deref().unwrap_or("");
            let decoded = decode_html_entities(raw_val);
            let mut has_dangerous = false;
            for part in decoded.split(';') {
                if matches!(resolve_reference(base, part), ResolvedRef::DangerousScheme) {
                    has_dangerous = true;
                    break;
                }
            }
            if has_dangerous {
                bundler.report.neutralized_urls += 1;
                continue;
            }
        }

        out.push(' ');
        out.push_str(&attr.raw_token);
    }

    if tag.self_closing {
        out.push_str(" />");
    } else {
        out.push('>');
    }
    Ok(out)
}

fn is_stripped_void_or_closing_tag(lower: &str) -> bool {
    matches!(
        lower,
        "script"
            | "iframe"
            | "object"
            | "applet"
            | "portal"
            | "frameset"
            | "foreignobject"
            | "embed"
            | "frame"
            | "base"
            | "link"
            | "meta"
    )
}

fn rewrite_markup(
    source: &str,
    effective_base: &CanonicalUrl,
    origin: CssOrigin,
    mode: MarkupMode,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;

    while pos < source.len() {
        let Some(lt_rel) = source[pos..].find('<') else {
            out.push_str(&source[pos..]);
            break;
        };
        out.push_str(&source[pos..pos + lt_rel]);
        pos += lt_rel;
        let rest = &source[pos..];

        if rest.starts_with("<!--") {
            let end = skip_html_comment(source, pos);
            out.push_str(&source[pos..end]);
            pos = end;
            continue;
        }

        if rest.starts_with("<!") {
            let end = skip_cdata_or_declaration(source, pos);
            out.push_str(&source[pos..end]);
            pos = end;
            continue;
        }

        if rest.starts_with("<?") {
            let end = skip_processing_instruction(source, pos);
            if mode == MarkupMode::SvgXml
                && rest.len() >= 6
                && rest[2..5].eq_ignore_ascii_case("xml")
                && rest[5..].chars().next().is_some_and(char::is_whitespace)
            {
                out.push_str(&source[pos..end]);
            }
            pos = end;
            continue;
        }

        if rest.starts_with("</") {
            if let Some((raw_name, close_lower, next_pos)) = parse_end_tag(source, pos) {
                if !is_stripped_void_or_closing_tag(&close_lower) {
                    out.push_str("</");
                    out.push_str(&raw_name);
                    out.push('>');
                }
                pos = next_pos;
            } else {
                out.push_str("&lt;/");
                pos += 2;
            }
            continue;
        }

        let Some(tag) = parse_start_tag(source, pos) else {
            out.push('<');
            pos += 1;
            continue;
        };
        pos = tag.end_pos;

        match tag.lower_name.as_str() {
            "script" => {
                bundler.report.stripped_scripts += 1;
                if !(mode == MarkupMode::SvgXml && tag.self_closing) {
                    pos = find_script_close(source, pos);
                }
            }
            "iframe" | "object" | "applet" | "portal" | "frameset" | "foreignobject" => {
                bundler.report.stripped_active_elements += 1;
                if !(mode == MarkupMode::SvgXml && tag.self_closing) {
                    pos = skip_stripped_element_subtree(source, pos, &tag.lower_name);
                }
            }
            "embed" | "frame" => {
                bundler.report.stripped_active_elements += 1;
            }
            "base" => {
                bundler.report.stripped_base_tags += 1;
            }
            "meta" => {
                let has_http_equiv = tag
                    .attrs
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case("http-equiv"));
                if has_http_equiv {
                    bundler.report.stripped_active_elements += 1;
                } else {
                    let emitted = emit_sanitized_start_tag(&tag, effective_base, origin, bundler)?;
                    out.push_str(&emitted);
                }
            }
            "link" => {
                if let Some(emitted) = emit_link_tag(&tag, effective_base, origin, bundler)? {
                    out.push_str(&emitted);
                }
            }
            "style" => {
                let emitted_open = emit_sanitized_start_tag(&tag, effective_base, origin, bundler)?;
                if mode == MarkupMode::SvgXml && tag.self_closing {
                    out.push_str(&emitted_open);
                } else {
                    let (body_end, after_close) = find_rawtext_close(source, pos, "style");
                    let body = &source[pos..body_end];
                    let css_out = css::rewrite_stylesheet(body, effective_base, origin, bundler)?;
                    out.push_str(&emitted_open);
                    out.push_str(&css_out);
                    out.push_str("</style>");
                    pos = after_close;
                }
            }
            "title" | "textarea" if mode == MarkupMode::Html => {
                let emitted_open = emit_sanitized_start_tag(&tag, effective_base, origin, bundler)?;
                let (body_end, after_close) = find_rawtext_close(source, pos, &tag.lower_name);
                out.push_str(&emitted_open);
                out.push_str(&source[pos..body_end]);
                out.push_str("</");
                out.push_str(&tag.raw_name);
                out.push('>');
                pos = after_close;
            }
            _ => {
                let emitted = emit_sanitized_start_tag(&tag, effective_base, origin, bundler)?;
                out.push_str(&emitted);
            }
        }
    }

    Ok(out)
}

pub(crate) fn rewrite_document(
    html: &str,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    let effective_base = detect_effective_base_url(html, &bundler.document_url);
    bundler.report.effective_base_url = effective_base.as_string();
    rewrite_markup(
        html,
        &effective_base,
        CssOrigin::HtmlDocument,
        MarkupMode::Html,
        bundler,
    )
}

pub(crate) fn rewrite_svg_asset(
    svg: &str,
    svg_url: &CanonicalUrl,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    rewrite_markup(
        svg,
        svg_url,
        CssOrigin::AssetDirectory,
        MarkupMode::SvgXml,
        bundler,
    )
}
