//! In-memory export of one caller-selected regular bookmark set. This module
//! does not discover a profile, request consent, open or write a file, or import
//! anything. Returned documents contain the caller-supplied titles and URLs.

use std::collections::BTreeMap;

use symul_library_model::bookmark_tree::{
    BookmarkId, BookmarkTree, Entry, EntryId, FolderId, InvalidTree, MAX_ENTRIES,
};
use url::Url;

use crate::library_session::BookmarkScope;

/// Includes the required markup and all entity expansion.
pub const MAX_EXPORT_BYTES: usize = 1_048_576;
pub const MAX_FIELD_BYTES: usize = 16_384;

#[derive(Clone, Copy)]
pub enum ExportEntry<'a> {
    Folder {
        id: FolderId,
        parent: Option<FolderId>,
        order: u32,
        title: &'a str,
    },
    Link {
        id: BookmarkId,
        parent: Option<FolderId>,
        order: u32,
        title: &'a str,
        address: &'a str,
    },
}

impl ExportEntry<'_> {
    pub(crate) fn placement(self) -> Entry {
        match self {
            Self::Folder {
                id, parent, order, ..
            } => Entry {
                id: EntryId::Folder(id),
                parent,
                order,
            },
            Self::Link {
                id, parent, order, ..
            } => Entry {
                id: EntryId::Bookmark(id),
                parent,
                order,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportError {
    PrivateScope,
    InvalidTree(InvalidTree),
    InvalidTitle,
    InvalidAddress,
    OutputTooLarge,
}

/// Serialize the complete tree using the Netscape bookmark HTML interchange
/// layout. Explicit HTTP(S) addresses with a host and no userinfo are admitted
/// using the URL parser, then entity-escaped without rewriting the input. A
/// malformed or unsupported row rejects the whole export; none is silently
/// dropped. This scope flag is a refusal check, not a profile identity proof.
pub fn export_bookmarks(
    scope: BookmarkScope,
    entries: &[ExportEntry<'_>],
) -> Result<String, ExportError> {
    if scope == BookmarkScope::Private {
        return Err(ExportError::PrivateScope);
    }
    if entries.len() > MAX_ENTRIES {
        return Err(ExportError::InvalidTree(InvalidTree::TooManyEntries));
    }

    let placements: Vec<_> = entries.iter().map(|entry| entry.placement()).collect();
    let tree = BookmarkTree::project(&placements).map_err(ExportError::InvalidTree)?;
    let by_id: BTreeMap<_, _> = placements
        .into_iter()
        .map(|entry| entry.id)
        .zip(entries.iter().copied())
        .collect();

    let mut output = Document(String::new());
    output.push(concat!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n",
        "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n",
        "<TITLE>Bookmarks</TITLE>\n",
        "<H1>Bookmarks</H1>\n",
        "<DL><p>\n",
    ))?;
    let mut open_folders = 0;
    for row in tree.rows() {
        while open_folders > row.depth {
            output.push("</DL><p>\n")?;
            open_folders -= 1;
        }
        match by_id[&row.id] {
            ExportEntry::Folder { title, .. } => {
                check_title(title)?;
                output.push("<DT><H3>")?;
                output.escape(title)?;
                output.push("</H3>\n<DL><p>\n")?;
                open_folders += 1;
            }
            ExportEntry::Link { title, address, .. } => {
                check_title(title)?;
                check_address(address)?;
                output.push("<DT><A HREF=\"")?;
                output.escape(address)?;
                output.push("\">")?;
                output.escape(title)?;
                output.push("</A>\n")?;
            }
        }
    }
    for _ in 0..=open_folders {
        output.push("</DL><p>\n")?;
    }
    Ok(output.0)
}

fn check_title(title: &str) -> Result<(), ExportError> {
    if title.len() > MAX_FIELD_BYTES || title.chars().any(char::is_control) {
        return Err(ExportError::InvalidTitle);
    }
    Ok(())
}

fn check_address(address: &str) -> Result<(), ExportError> {
    if address.len() > MAX_FIELD_BYTES
        || address.contains('\\')
        || address
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(ExportError::InvalidAddress);
    }
    let (scheme, rest) = address
        .split_once("://")
        .ok_or(ExportError::InvalidAddress)?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(ExportError::InvalidAddress);
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Reject even an empty userinfo marker the parser might normalize away.
    if authority.is_empty() || authority.contains('@') {
        return Err(ExportError::InvalidAddress);
    }
    let parsed = Url::parse(address).map_err(|_| ExportError::InvalidAddress)?;
    if parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ExportError::InvalidAddress);
    }
    Ok(())
}

struct Document(String);

impl Document {
    fn push(&mut self, text: &str) -> Result<(), ExportError> {
        if text.len() > MAX_EXPORT_BYTES - self.0.len() {
            return Err(ExportError::OutputTooLarge);
        }
        self.0.push_str(text);
        Ok(())
    }

    fn escape(&mut self, text: &str) -> Result<(), ExportError> {
        let mut last = 0;
        for (index, ch) in text.char_indices() {
            let escaped = match ch {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&#39;",
                _ => continue,
            };
            self.push(&text[last..index])?;
            self.push(escaped)?;
            // All substituted characters are one-byte ASCII.
            last = index + 1;
        }
        self.push(&text[last..])
    }
}
