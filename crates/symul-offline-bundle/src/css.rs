//! CSS3 comment, string, `@import`, and `url(...)` scanner and rewriter.

use super::url_resolve::CanonicalUrl;
use super::{BundleError, Bundler, CssOrigin};

fn is_css_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || !ch.is_ascii()
}

fn starts_with_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    let Some(prefix) = haystack.get(..needle_lower.len()) else {
        return false;
    };
    prefix.eq_ignore_ascii_case(needle_lower)
}

fn skip_comment(input: &str, start: usize) -> usize {
    match input[start + 2..].find("*/") {
        Some(offset) => start + 2 + offset + 2,
        None => input.len(),
    }
}

fn skip_ws_and_comments(input: &str, mut pos: usize) -> usize {
    while pos < input.len() {
        let rest = &input[pos..];
        if rest.starts_with("/*") {
            pos = skip_comment(input, pos);
        } else if let Some(ch) = rest.chars().next() {
            if ch.is_ascii_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    pos
}

fn decode_css_escape(input: &str, backslash_pos: usize) -> (Option<char>, usize) {
    let after = backslash_pos + 1;
    if after >= input.len() {
        return (Some('\u{fffd}'), input.len());
    }
    let rest = &input[after..];
    let Some(first) = rest.chars().next() else {
        return (None, input.len());
    };
    if matches!(first, '\n' | '\r' | '\x0c') {
        let mut next = after + first.len_utf8();
        if first == '\r' && input[next..].starts_with('\n') {
            next += 1;
        }
        return (None, next);
    }
    if first.is_ascii_hexdigit() {
        let mut end = after;
        let mut digits = 0;
        let mut value: u32 = 0;
        for ch in rest.chars() {
            if digits < 6 && ch.is_ascii_hexdigit() {
                value = value * 16 + ch.to_digit(16).unwrap_or(0);
                end += ch.len_utf8();
                digits += 1;
            } else {
                break;
            }
        }
        if input[end..].starts_with("\r\n") {
            end += 2;
        } else if let Some(ws) = input[end..].chars().next()
            && matches!(ws, ' ' | '\t' | '\n' | '\r' | '\x0c')
        {
            end += ws.len_utf8();
        }
        let decoded = char::from_u32(value)
            .filter(|&c| c != '\0')
            .unwrap_or('\u{fffd}');
        return (Some(decoded), end);
    }
    (Some(first), after + first.len_utf8())
}

fn parse_quoted_string(input: &str, start: usize) -> Option<(String, usize)> {
    let quote = input[start..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut pos = start + 1;
    let mut unescaped = String::new();
    while pos < input.len() {
        let ch = input[pos..].chars().next()?;
        if ch == quote {
            return Some((unescaped, pos + 1));
        }
        if ch == '\\' {
            let (decoded, next) = decode_css_escape(input, pos);
            if let Some(c) = decoded {
                unescaped.push(c);
            }
            pos = next;
        } else if matches!(ch, '\n' | '\r' | '\x0c') {
            return None;
        } else {
            unescaped.push(ch);
            pos += ch.len_utf8();
        }
    }
    None
}

fn skip_raw_string(input: &str, start: usize) -> usize {
    let Some(quote) = input[start..].chars().next() else {
        return input.len();
    };
    let mut pos = start + 1;
    while pos < input.len() {
        let Some(ch) = input[pos..].chars().next() else {
            break;
        };
        if ch == '\\' {
            pos += 1;
            if let Some(escaped) = input[pos..].chars().next() {
                pos += escaped.len_utf8();
            }
        } else {
            pos += ch.len_utf8();
            if ch == quote {
                break;
            }
        }
    }
    pos
}

/// Parses `url(...)` starting at `u` of `url(`. Returns `(decoded_url, end_pos)`.
fn parse_url_function(input: &str, start: usize) -> Option<(String, usize)> {
    if !starts_with_ignore_ascii_case(&input[start..], "url(") {
        return None;
    }
    let mut pos = skip_ws_and_comments(input, start + 4);
    if pos >= input.len() {
        return None;
    }
    let first = input[pos..].chars().next()?;
    if first == '"' || first == '\'' {
        let (decoded, after_str) = parse_quoted_string(input, pos)?;
        let after_ws = skip_ws_and_comments(input, after_str);
        if input[after_ws..].starts_with(')') {
            return Some((decoded, after_ws + 1));
        }
        return None;
    }

    let mut decoded = String::new();
    while pos < input.len() {
        if input[pos..].starts_with("/*") {
            pos = skip_comment(input, pos);
            break;
        }
        let ch = input[pos..].chars().next()?;
        if ch == ')' {
            return Some((decoded, pos + 1));
        }
        if ch.is_ascii_whitespace() {
            pos = skip_ws_and_comments(input, pos);
            if input[pos..].starts_with(')') {
                return Some((decoded, pos + 1));
            }
            return None;
        }
        if matches!(ch, '"' | '\'' | '(') {
            return None;
        }
        if ch == '\\' {
            let (esc, next) = decode_css_escape(input, pos);
            if let Some(c) = esc {
                decoded.push(c);
            }
            pos = next;
        } else {
            decoded.push(ch);
            pos += ch.len_utf8();
        }
    }
    None
}

fn skip_malformed_url(input: &str, start: usize) -> usize {
    let mut pos = start + 4;
    while pos < input.len() {
        if input[pos..].starts_with("/*") {
            pos = skip_comment(input, pos);
            continue;
        }
        let Some(ch) = input[pos..].chars().next() else {
            break;
        };
        if ch == '"' || ch == '\'' {
            pos = skip_raw_string(input, pos);
        } else if ch == ')' {
            return pos + 1;
        } else if matches!(ch, ';' | '}') {
            return pos;
        } else {
            pos += ch.len_utf8();
        }
    }
    input.len()
}

fn find_statement_end(input: &str, mut pos: usize) -> (usize, usize) {
    let mut paren_depth: usize = 0;
    while pos < input.len() {
        if input[pos..].starts_with("/*") {
            pos = skip_comment(input, pos);
            continue;
        }
        let Some(ch) = input[pos..].chars().next() else {
            break;
        };
        if ch == '"' || ch == '\'' {
            pos = skip_raw_string(input, pos);
        } else if ch == '(' {
            paren_depth += 1;
            pos += 1;
        } else if ch == ')' {
            paren_depth = paren_depth.saturating_sub(1);
            pos += 1;
        } else if ch == ';' && paren_depth == 0 {
            return (pos, pos + 1);
        } else if ch == '{' && paren_depth == 0 {
            let close = skip_brace_block(input, pos);
            return (pos, close);
        } else {
            pos += ch.len_utf8();
        }
    }
    (input.len(), input.len())
}

fn skip_brace_block(input: &str, start: usize) -> usize {
    let mut depth: usize = 0;
    let mut pos = start;
    while pos < input.len() {
        if input[pos..].starts_with("/*") {
            pos = skip_comment(input, pos);
            continue;
        }
        let Some(ch) = input[pos..].chars().next() else {
            break;
        };
        if ch == '"' || ch == '\'' {
            pos = skip_raw_string(input, pos);
        } else if ch == '{' {
            depth += 1;
            pos += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
            pos += 1;
            if depth == 0 {
                return pos;
            }
        } else {
            pos += ch.len_utf8();
        }
    }
    input.len()
}

fn escape_css_string(value: &str, quote: char) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push(quote);
    for ch in value.chars() {
        if ch == quote || ch == '\\' {
            out.push('\\');
            out.push(ch);
        } else if matches!(ch, '\n' | '\r' | '\x0c') {
            out.push_str("\\a ");
        } else {
            out.push(ch);
        }
    }
    out.push(quote);
    out
}

fn match_at_import(input: &str, pos: usize) -> Option<usize> {
    if !starts_with_ignore_ascii_case(&input[pos..], "@import") {
        return None;
    }
    let after = pos + 7;
    if let Some(next_ch) = input[after..].chars().next()
        && is_css_ident_char(next_ch)
    {
        return None;
    }
    Some(after)
}

fn rewrite_css_internal(
    css: &str,
    base: &CanonicalUrl,
    origin: CssOrigin,
    quote: char,
    allow_imports: bool,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    let mut out = String::with_capacity(css.len());
    let mut pos = 0;
    let mut prev_ident_or_escape = false;

    while pos < css.len() {
        let rest = &css[pos..];
        if rest.starts_with("/*") {
            let end = skip_comment(css, pos);
            out.push_str(&css[pos..end]);
            pos = end;
            prev_ident_or_escape = false;
            continue;
        }

        let Some(ch) = rest.chars().next() else {
            break;
        };

        if ch == '"' || ch == '\'' {
            let end = skip_raw_string(css, pos);
            out.push_str(&css[pos..end]);
            pos = end;
            prev_ident_or_escape = false;
            continue;
        }

        if let Some(after_kw) = match_at_import(css, pos) {
            let spec_pos = skip_ws_and_comments(css, after_kw);
            let parsed_spec = if spec_pos < css.len() {
                let spec_ch = css[spec_pos..].chars().next().unwrap_or('\0');
                if spec_ch == '"' || spec_ch == '\'' {
                    parse_quoted_string(css, spec_pos)
                } else {
                    parse_url_function(css, spec_pos)
                }
            } else {
                None
            };

            if allow_imports && let Some((raw_target, after_spec)) = parsed_spec {
                let (tail_end, next_pos) = find_statement_end(css, after_spec);
                let tail = &css[after_spec..tail_end];
                if let Some(rel_path) = bundler.resolve_stylesheet(base, &raw_target, origin)? {
                    let quoted = escape_css_string(&rel_path, quote);
                    out.push_str("@import ");
                    out.push_str(&quoted);
                    out.push_str(tail);
                    out.push(';');
                } else {
                    out.push_str("/* omitted @import */");
                }
                pos = next_pos;
            } else {
                let (_, next_pos) = find_statement_end(css, after_kw);
                bundler.report.omitted_unbundled_references += 1;
                out.push_str("/* omitted @import */");
                pos = next_pos;
            }
            prev_ident_or_escape = false;
            continue;
        }

        if !prev_ident_or_escape && starts_with_ignore_ascii_case(rest, "url(") {
            if let Some((raw_url, next_pos)) = parse_url_function(css, pos) {
                let rewritten = bundler.resolve_subresource(base, &raw_url, origin, true)?;
                let target = rewritten.as_deref().unwrap_or("data:,");
                let quoted = escape_css_string(target, quote);
                out.push_str("url(");
                out.push_str(&quoted);
                out.push(')');
                pos = next_pos;
            } else {
                let next_pos = skip_malformed_url(css, pos);
                bundler.report.omitted_unbundled_references += 1;
                let quoted = escape_css_string("data:,", quote);
                out.push_str("url(");
                out.push_str(&quoted);
                out.push(')');
                pos = next_pos;
            }
            prev_ident_or_escape = false;
            continue;
        }

        out.push(ch);
        pos += ch.len_utf8();
        prev_ident_or_escape = is_css_ident_char(ch) || ch == '\\';
    }

    Ok(out)
}

pub(crate) fn rewrite_stylesheet(
    css: &str,
    base: &CanonicalUrl,
    origin: CssOrigin,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    rewrite_css_internal(css, base, origin, '"', true, bundler)
}

pub(crate) fn rewrite_inline_declarations(
    declarations: &str,
    base: &CanonicalUrl,
    origin: CssOrigin,
    bundler: &mut Bundler<'_>,
) -> Result<String, BundleError> {
    rewrite_css_internal(declarations, base, origin, '\'', false, bundler)
}
