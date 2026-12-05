//! A bounded suggestion for a saved document name. Never resolves a path.

const MAX_TITLE_UNITS: usize = 120;
const MAX_TITLE_BYTES: usize = 180;
const MAX_SCANNED_SCALARS: usize = 2_048;

/// Returns an HTML filename leaf, not a destination or an overwrite decision.
/// A fixed prefix excludes Windows device basenames. The title cannot set
/// an extension, path separator, drive name, or hidden-file prefix.
pub fn html_export_leaf(title: &str) -> String {
    let mut slug = String::new();
    let mut units = 0;
    let mut separator = false;
    for ch in title.chars().take(MAX_SCANNED_SCALARS) {
        if !ch.is_alphanumeric() {
            separator = !slug.is_empty();
            continue;
        }
        let gap = usize::from(separator);
        if units + gap + ch.len_utf16() > MAX_TITLE_UNITS
            || slug.len() + gap + ch.len_utf8() > MAX_TITLE_BYTES
        {
            break;
        }
        if separator {
            slug.push('-');
        }
        slug.push(ch);
        units += gap + ch.len_utf16();
        separator = false;
    }
    if slug.is_empty() {
        String::from("page.html")
    } else {
        format!("page-{slug}.html")
    }
}
