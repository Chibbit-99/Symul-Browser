//! In-memory review candidate for the exact Symul bookmark HTML export format.
//! This does not open a file, discover or bind a profile, confer write authority,
//! or accept a general Netscape/HTML document. A caller must keep raw rows out
//! of logs and UI, and separately authorize, validate and remap any future
//! import into an existing bookmark tree.

use symul_library_model::bookmark_tree::{BookmarkId, FolderId, MAX_DEPTH, MAX_ENTRIES};

use crate::{
    bookmark_export::{ExportEntry, MAX_EXPORT_BYTES, MAX_FIELD_BYTES, export_bookmarks},
    library_session::BookmarkScope,
};

const OPEN: &str = "<DL><p>\n";
const CLOSE: &str = "</DL><p>\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportError {
    PrivateScope,
    InputTooLarge,
    InvalidUtf8,
    UnsupportedFormat,
    TooManyEntries,
    TooDeep,
    UnsupportedContents,
}

/// A fully validated candidate. Do not log its text or addresses.
/// The IDs and order positions are local to this candidate, not store IDs.
pub struct BookmarkImportCandidate {
    rows: Vec<Row>,
    folders: usize,
}

impl BookmarkImportCandidate {
    pub fn folder_count(&self) -> usize {
        self.folders
    }

    pub fn link_count(&self) -> usize {
        self.rows.len() - self.folders
    }

    /// File-local entries in mixed sibling order with each folder before its
    /// descendants. These are raw data for a future reviewed merge, not captions,
    /// navigation targets, commands, or authorization to save.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = ExportEntry<'_>> {
        self.rows.iter().enumerate().map(|(index, row)| {
            let id = index as u64 + 1;
            match &row.fields {
                Fields::Folder(title) => ExportEntry::Folder {
                    id: FolderId(id),
                    parent: row.parent,
                    order: row.order,
                    title,
                },
                Fields::Link { title, address } => ExportEntry::Link {
                    id: BookmarkId(id),
                    parent: row.parent,
                    order: row.order,
                    title,
                    address,
                },
            }
        })
    }
}

struct Row {
    parent: Option<FolderId>,
    order: u32,
    fields: Fields,
}

enum Fields {
    Folder(String),
    Link { title: String, address: String },
}

struct Level {
    parent: Option<FolderId>,
    next_order: u32,
}

/// Accept plain UTF-8 bytes only if they match the current Symul serializer's
/// output byte for byte after parsing. This deliberately rejects a BOM, CRLF,
/// alternative entity spellings, markup/attributes not written by Symul, and
/// trailing bytes. A data edit in the same exact grammar can remain valid:
/// this check is neither a signature nor proof of the file's origin.
pub fn parse_symul_bookmarks(
    scope: BookmarkScope,
    input: &[u8],
) -> Result<BookmarkImportCandidate, ImportError> {
    if scope == BookmarkScope::Private {
        return Err(ImportError::PrivateScope);
    }
    if input.len() > MAX_EXPORT_BYTES {
        return Err(ImportError::InputTooLarge);
    }
    let document = std::str::from_utf8(input).map_err(|_| ImportError::InvalidUtf8)?;
    // Share the format's fixed preamble rather than maintaining a second copy.
    let empty = export_bookmarks(scope, &[]).map_err(|_| ImportError::UnsupportedFormat)?;
    let prefix = empty
        .strip_suffix(CLOSE)
        .ok_or(ImportError::UnsupportedFormat)?;
    let body = document
        .strip_prefix(prefix)
        .ok_or(ImportError::UnsupportedFormat)?;

    let mut lines = body.split_inclusive('\n');
    let mut levels = vec![Level {
        parent: None,
        next_order: 0,
    }];
    let mut candidate = BookmarkImportCandidate {
        rows: Vec::new(),
        folders: 0,
    };
    while let Some(line) = lines.next() {
        if line == CLOSE {
            levels.pop();
            if levels.is_empty() {
                if lines.next().is_some() {
                    return Err(ImportError::UnsupportedFormat);
                }
                // Reuse the current whole-tree, bounded-title and explicit
                // credential-free HTTP(S) URL validation. The exact comparison
                // also rejects alternative entity or structural spellings.
                let entries: Vec<_> = candidate.entries().collect();
                let canonical = export_bookmarks(scope, &entries)
                    .map_err(|_| ImportError::UnsupportedContents)?;
                return if canonical.as_bytes() == input {
                    Ok(candidate)
                } else {
                    Err(ImportError::UnsupportedFormat)
                };
            }
            continue;
        }
        if candidate.rows.len() == MAX_ENTRIES {
            return Err(ImportError::TooManyEntries);
        }
        // Root rows have depth zero. A folder exactly at MAX_DEPTH may be
        // empty, but the next record inside it exceeds the limit.
        if levels.len() > MAX_DEPTH + 1 {
            return Err(ImportError::TooDeep);
        }

        let level = levels.last_mut().ok_or(ImportError::UnsupportedFormat)?;
        let (parent, order) = (level.parent, level.next_order);
        level.next_order += 1;
        let fields = if let Some(title) = line
            .strip_prefix("<DT><H3>")
            .and_then(|line| line.strip_suffix("</H3>\n"))
        {
            if lines.next() != Some(OPEN) {
                return Err(ImportError::UnsupportedFormat);
            }
            let id = FolderId(candidate.rows.len() as u64 + 1);
            levels.push(Level {
                parent: Some(id),
                next_order: 0,
            });
            candidate.folders += 1;
            Fields::Folder(decode_field(title)?)
        } else if let Some((address, title)) = line
            .strip_prefix("<DT><A HREF=\"")
            .and_then(|line| line.strip_suffix("</A>\n"))
            .and_then(|line| line.split_once("\">"))
        {
            Fields::Link {
                title: decode_field(title)?,
                address: decode_field(address)?,
            }
        } else {
            return Err(ImportError::UnsupportedFormat);
        };
        candidate.rows.push(Row {
            parent,
            order,
            fields,
        });
    }
    Err(ImportError::UnsupportedFormat)
}

fn decode_field(mut source: &str) -> Result<String, ImportError> {
    let mut decoded = String::new();
    // Decode each entity exactly once; a decoded ampersand is not resubmitted.
    while let Some((before, entity)) = source.split_once('&') {
        if decoded.len() + before.len() >= MAX_FIELD_BYTES {
            return Err(ImportError::UnsupportedContents);
        }
        decoded.push_str(before);
        let mut replacement = None;
        for (encoding, literal) in [
            ("amp;", '&'),
            ("lt;", '<'),
            ("gt;", '>'),
            ("quot;", '"'),
            ("#39;", '\''),
        ] {
            if let Some(rest) = entity.strip_prefix(encoding) {
                replacement = Some((rest, literal));
                break;
            }
        }
        let (remaining, literal) = replacement.ok_or(ImportError::UnsupportedFormat)?;
        decoded.push(literal);
        source = remaining;
    }
    if decoded.len() + source.len() > MAX_FIELD_BYTES {
        return Err(ImportError::UnsupportedContents);
    }
    decoded.push_str(source);
    Ok(decoded)
}
