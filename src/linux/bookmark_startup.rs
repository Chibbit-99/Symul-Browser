//! Load one explicit Linux bookmark store into inert, bounded native labels.

use std::path::Path;

use symul_bookmark_store::{Record, Snapshot, linux_read::OwnedBookmarkDirectory};

use super::{bookmark_reopen_bridge::GrantedRoot, link_shelf};

const MAX_VISIBLE_TITLES: usize = 8;
const MAX_TITLE_CHARS: usize = 72;
const UNTITLED: &str = "Untitled bookmark";

// Deliberately not Debug. No path, raw record, URL or filesystem error enters
// this preview. Titles are user text, not a trust or privacy signal.
pub(super) enum BookmarkPreview {
    Unavailable,
    Ready { titles: Vec<String>, total: usize },
}

/// The preview and optional opaque reopen target share precisely one read grant.
pub(super) struct LoadedBookmarks {
    pub(super) preview: BookmarkPreview,
    pub(super) reopen: Option<GrantedRoot>,
}

pub(super) fn load(directory: Option<&Path>) -> Option<LoadedBookmarks> {
    let directory = directory?;
    let loaded = match OwnedBookmarkDirectory::open(directory).and_then(|store| store.read()) {
        Ok(snapshot) => LoadedBookmarks {
            preview: project(&snapshot),
            reopen: GrantedRoot::from_snapshot(&snapshot, link_shelf::eligible_root),
        },
        Err(_) => LoadedBookmarks {
            preview: BookmarkPreview::Unavailable,
            reopen: None,
        },
    };
    Some(loaded)
}

#[cfg(test)]
fn load_preview(directory: Option<&Path>) -> Option<BookmarkPreview> {
    load(directory).map(|bookmarks| bookmarks.preview)
}

fn project(snapshot: &Snapshot) -> BookmarkPreview {
    let mut total = 0;
    let mut titles = Vec::with_capacity(MAX_VISIBLE_TITLES);
    for record in snapshot.records() {
        let Record::Link { title, .. } = record else {
            continue;
        };
        total += 1;
        if titles.len() < MAX_VISIBLE_TITLES {
            titles.push(display_title(title));
        }
    }
    BookmarkPreview::Ready { titles, total }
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
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use symul_bookmark_store::{DATA_FILE, STAGING_FILE, Store};

    use super::*;

    #[test]
    fn guarded_startup_reads_once_and_projects_only_ordered_bookmark_titles() {
        let fixture = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        assert!(load_preview(None).is_none());
        assert!(matches!(
            load_preview(Some(&fixture.path().join("missing"))),
            Some(BookmarkPreview::Unavailable)
        ));
        assert!(matches!(
            load_preview(Some(fixture.path())),
            Some(BookmarkPreview::Ready { titles, total: 0 }) if titles.is_empty()
        ));
        assert!(fs::read_dir(fixture.path()).unwrap().next().is_none());

        let folder = Record::Folder {
            id: 50,
            parent: None,
            order: 0,
            title: "Folder must not appear".into(),
        };
        let rows = (0..12).rev().map(|order| Record::Link {
            id: u64::from(order) + 1,
            parent: Some(50),
            order,
            title: format!("Étiquette {order}"),
            url: "http://example.invalid/private-path?q=secret#fragment".into(),
        });
        let snapshot = Snapshot::new(rows.chain([folder]).collect()).unwrap();
        Store::open(fixture.path()).unwrap().save(snapshot).unwrap();
        let data = fixture.path().join(DATA_FILE);
        fs::set_permissions(&data, fs::Permissions::from_mode(0o600)).unwrap();
        let bytes = fs::read(&data).unwrap();
        let mode = fs::metadata(&data).unwrap().permissions().mode();
        let preview = load_preview(Some(fixture.path())).unwrap();
        let BookmarkPreview::Ready { titles, total } = preview else {
            panic!("the synthetic bookmark store was not available");
        };
        assert_eq!(total, 12);
        assert_eq!(
            titles,
            (0..8)
                .map(|order| format!("Étiquette {order}"))
                .collect::<Vec<_>>()
        );
        assert_eq!(fs::read(&data).unwrap(), bytes);
        assert_eq!(fs::metadata(&data).unwrap().permissions().mode(), mode);
        assert!(!fixture.path().join(STAGING_FILE).exists());

        fs::write(&data, b"synthetic corrupt bookmark fixture").unwrap();
        assert!(matches!(
            load_preview(Some(fixture.path())),
            Some(BookmarkPreview::Unavailable)
        ));
    }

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
}
