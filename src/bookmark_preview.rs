//! Portable presentation model for explicitly supplied bookmark previews.
//! No platform, store, URL, browser, or filesystem access lives here. The host
//! must prove ownership before supplying records; this model confers none.

use symul_library_model::bookmark_tree::MAX_ENTRIES;

use crate::bookmark_export::MAX_EXPORT_BYTES;

pub mod open_review;

// Match the current bookmark store's per-title UTF-8 byte bound. This model
// deliberately does not depend on the Linux-only store adapter.
const MAX_TITLE_INPUT_BYTES: usize = 16_384;
const MAX_PREVIEW_TITLES: usize = 32;
const MAX_TITLE_CHARS: usize = 72;
const UNTITLED: &str = "Untitled bookmark";

// Deliberately not Debug: even sanitized titles are private user text.
pub enum BookmarkPreview {
    Unavailable,
    Ready(BookmarkTitleSample),
}

/// Only the projector can construct or change the bounded sanitized sample.
pub struct BookmarkTitleSample {
    titles: Vec<String>,
    total: usize,
    launch_export_size: Option<BookmarkLaunchExportSize>,
}

/// Numeric-only facts about one already-projected launch snapshot. This does
/// not authenticate the producer, attest file presence, or grant export authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookmarkLaunchExportSize {
    pub folders: usize,
    pub links: usize,
    pub html_bytes: usize,
}

impl BookmarkTitleSample {
    pub fn titles(&self) -> &[String] {
        &self.titles
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn launch_export_size(&self) -> Option<BookmarkLaunchExportSize> {
        self.launch_export_size
    }
}

impl BookmarkPreview {
    /// Project the supplied link titles in exactly their supplied order.
    /// Empty input produces a ready, empty preview. An over-limit input
    /// produces no partial sample. No IDs, URLs, or ownership proofs enter.
    pub fn from_titles<'a>(titles: impl IntoIterator<Item = &'a str>) -> Self {
        let mut total = 0;
        let mut sample = Vec::with_capacity(MAX_PREVIEW_TITLES);
        for title in titles {
            if total == MAX_ENTRIES || title.len() > MAX_TITLE_INPUT_BYTES {
                return Self::Unavailable;
            }
            total += 1;
            if sample.len() < MAX_PREVIEW_TITLES {
                sample.push(display_title(title));
            }
        }
        Self::Ready(BookmarkTitleSample {
            titles: sample,
            total,
            launch_export_size: None,
        })
    }

    /// Add counts derived by the host from the same already-selected
    /// launch snapshot. Empty input has no summary: the existing reader
    /// intentionally treats an absent file and a valid empty tree alike.
    pub fn with_launch_export_size(mut self, folders: usize, html_bytes: usize) -> Self {
        if let Self::Ready(sample) = &mut self {
            sample.launch_export_size = (folders
                .checked_add(sample.total)
                .is_some_and(|count| (1..=MAX_ENTRIES).contains(&count))
                && (1..=MAX_EXPORT_BYTES).contains(&html_bytes))
            .then_some(BookmarkLaunchExportSize {
                folders,
                links: sample.total,
                html_bytes,
            });
        }
        self
    }
}

fn display_title(title: &str) -> String {
    // This intentionally rejects some ordinary punctuation. Do not display
    // likely URLs, path/query syntax, or directional/hidden control text as
    // names. Arbitrary user-supplied prose can still contain private words.
    if title.chars().any(is_hidden_control)
        || title.trim().is_empty()
        || title.contains([':', '/', '\\', '@', '?', '#', '='])
        || title.split_whitespace().any(looks_like_site)
    {
        return UNTITLED.into();
    }
    let joined = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = joined.chars();
    let mut clipped: String = chars.by_ref().take(MAX_TITLE_CHARS).collect();
    if chars.next().is_some() {
        clipped.pop();
        clipped.push('…');
    }
    clipped
}

fn is_hidden_control(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

fn looks_like_site(word: &str) -> bool {
    let word = word.trim_matches(['(', ')', '[', ']', ',', ';', '.', '\'', '"']);
    let Some((prefix, suffix)) = word.rsplit_once('.') else {
        return false;
    };
    if prefix.is_empty()
        || !word
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'-'))
    {
        return false;
    }
    (suffix.len() >= 2 && suffix.bytes().all(|ch| ch.is_ascii_alphabetic()))
        || (word.bytes().all(|ch| ch.is_ascii_digit() || ch == b'.')
            && word.split('.').count() == 4)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn title_sanitizer_masks_control_and_address_like_text_without_new_authority() {
        for title in [
            "",
            "   ",
            "Visible\u{202e}title",
            "\u{200b}",
            "Visible\nnew line",
            "\nVisible title",
            "ftp:example.invalid",
            "https://example.invalid",
            "user@example.invalid",
            "example.invalid",
            "visit 127.0.0.1 now",
            "q=private",
            "?key",
            "#fragment",
            "a/b",
            "c\\d",
        ] {
            assert_eq!(display_title(title), UNTITLED);
        }
        assert_eq!(display_title("  Résumé   α  "), "Résumé α");
        let clipped = display_title(&"é".repeat(MAX_TITLE_CHARS + 10));
        assert_eq!(clipped.chars().count(), MAX_TITLE_CHARS);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn empty_and_full_ordered_inputs_keep_exact_counts_and_a_fixed_sample() {
        assert!(matches!(
            BookmarkPreview::from_titles([]),
            BookmarkPreview::Ready(sample) if sample.total() == 0 && sample.titles().is_empty()
        ));
        let labels = (0..MAX_ENTRIES)
            .map(|index| format!("Étiquette {index}"))
            .collect::<Vec<_>>();
        let BookmarkPreview::Ready(sample) =
            BookmarkPreview::from_titles(labels.iter().map(String::as_str))
        else {
            panic!("full bounded fixture did not produce a sample");
        };
        assert_eq!(sample.total(), MAX_ENTRIES);
        assert_eq!(sample.titles(), &labels[..MAX_PREVIEW_TITLES]);
    }

    #[test]
    fn launch_size_validates_bounds_without_overwriting_titles() {
        fn ready(value: BookmarkPreview) -> BookmarkTitleSample {
            match value {
                BookmarkPreview::Ready(sample) => sample,
                BookmarkPreview::Unavailable => panic!("expected synthetic title sample"),
            }
        }
        let sample = ready(BookmarkPreview::from_titles(["One"]).with_launch_export_size(2, 500));
        assert_eq!(sample.titles(), ["One"]);
        assert_eq!(sample.total(), 1);
        assert_eq!(
            sample.launch_export_size(),
            Some(BookmarkLaunchExportSize {
                folders: 2,
                links: 1,
                html_bytes: 500
            })
        );
        for (folders, bytes) in [
            (usize::MAX, 1),
            (MAX_ENTRIES, 1),
            (0, 0),
            (0, MAX_EXPORT_BYTES + 1),
        ] {
            assert!(
                ready(
                    BookmarkPreview::from_titles(["One"]).with_launch_export_size(folders, bytes)
                )
                .launch_export_size()
                .is_none()
            );
        }
        assert!(
            ready(BookmarkPreview::from_titles([]).with_launch_export_size(0, 177))
                .launch_export_size()
                .is_none()
        );
        assert_eq!(
            ready(BookmarkPreview::from_titles([]).with_launch_export_size(1, 177))
                .launch_export_size()
                .unwrap()
                .links,
            0
        );
    }

    #[test]
    fn oversized_sources_fail_closed_without_unbounded_iteration() {
        let pulls = Cell::new(0);
        assert!(matches!(
            BookmarkPreview::from_titles(std::iter::repeat("Test").inspect(|_| {
                pulls.set(pulls.get() + 1);
            })),
            BookmarkPreview::Unavailable
        ));
        assert_eq!(pulls.get(), MAX_ENTRIES + 1);

        let long = "é".repeat(MAX_TITLE_INPUT_BYTES / 2 + 1);
        let input = std::iter::repeat_n("Visible", MAX_PREVIEW_TITLES).chain([long.as_str()]);
        assert!(matches!(
            BookmarkPreview::from_titles(input),
            BookmarkPreview::Unavailable
        ));
    }
}
