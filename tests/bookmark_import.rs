use symul::{
    bookmark_export::{ExportEntry, MAX_EXPORT_BYTES, MAX_FIELD_BYTES, export_bookmarks},
    bookmark_import::{ImportError, parse_symul_bookmarks},
    library_session::BookmarkScope,
};
use symul_library_model::bookmark_tree::{BookmarkId, FolderId, MAX_DEPTH, MAX_ENTRIES};

const REGULAR: BookmarkScope = BookmarkScope::Regular;
const CLOSE: &str = "</DL><p>\n";

fn document(body: &str) -> String {
    let empty = export_bookmarks(REGULAR, &[]).unwrap();
    format!("{}{body}{CLOSE}", empty.strip_suffix(CLOSE).unwrap())
}

fn refusal(bytes: &[u8]) -> Option<ImportError> {
    parse_symul_bookmarks(REGULAR, bytes).err()
}

#[test]
fn exact_round_trip_preserves_mixed_order_empty_and_same_named_folders() {
    let repeated = "hTtPS://EXAMPLE.invalid:443/Raw?q=a&literal=&amp;#Part";
    let entries = [
        ExportEntry::Link {
            id: BookmarkId(9),
            parent: Some(FolderId(7)),
            order: 8,
            title: "Nested Café \"quote\" &amp; <例> 'text'",
            address: repeated,
        },
        ExportEntry::Folder {
            id: FolderId(2),
            parent: Some(FolderId(7)),
            order: 5,
            title: "same name",
        },
        ExportEntry::Folder {
            id: FolderId(7),
            parent: None,
            order: 9,
            title: "Root",
        },
        ExportEntry::Link {
            id: BookmarkId(50),
            parent: None,
            order: 31,
            title: "After folder",
            address: repeated,
        },
        ExportEntry::Folder {
            id: FolderId(3),
            parent: Some(FolderId(7)),
            order: 0,
            title: "same name",
        },
        ExportEntry::Folder {
            id: FolderId(4),
            parent: Some(FolderId(3)),
            order: 41,
            title: "Empty nested",
        },
    ];
    let html = export_bookmarks(REGULAR, &entries).unwrap();
    let imported = parse_symul_bookmarks(REGULAR, html.as_bytes()).unwrap();
    assert_eq!((imported.folder_count(), imported.link_count()), (4, 2));
    let rows: Vec<_> = imported.entries().collect();
    assert!(matches!(&rows[..], [
        ExportEntry::Folder { id: FolderId(1), parent: None, order: 0, title: "Root" },
        ExportEntry::Folder { id: FolderId(2), parent: Some(FolderId(1)), order: 0, title: "same name" },
        ExportEntry::Folder { id: FolderId(3), parent: Some(FolderId(2)), order: 0, title: "Empty nested" },
        ExportEntry::Folder { id: FolderId(4), parent: Some(FolderId(1)), order: 1, title: "same name" },
        ExportEntry::Link { id: BookmarkId(5), parent: Some(FolderId(1)), order: 2,
            title: "Nested Café \"quote\" &amp; <例> 'text'", address },
        ExportEntry::Link { id: BookmarkId(6), parent: None, order: 1, title: "After folder", address: second },
    ] if *address == repeated && *second == repeated));
    assert_eq!(export_bookmarks(REGULAR, &rows).unwrap(), html);
}

#[test]
fn empty_document_and_same_grammar_data_edits_remain_valid() {
    let empty = export_bookmarks(REGULAR, &[]).unwrap();
    let parsed = parse_symul_bookmarks(REGULAR, empty.as_bytes()).unwrap();
    assert_eq!(
        (
            parsed.folder_count(),
            parsed.link_count(),
            parsed.entries().len()
        ),
        (0, 0, 0)
    );
    let edit = document("<DT><A HREF=\"https://example.invalid/\">Manually written data</A>\n");
    let parsed = parse_symul_bookmarks(REGULAR, edit.as_bytes()).unwrap();
    assert!(matches!(
        parsed.entries().next(),
        Some(ExportEntry::Link {
            title: "Manually written data",
            ..
        })
    ));
}

#[test]
fn malformed_noncanonical_or_external_markup_is_rejected_as_a_whole() {
    let good = document("<DT><H3>Valid &amp; ordinary</H3>\n<DL><p>\n</DL><p>\n");
    for bytes in [
        format!("\u{feff}{good}"),
        good.replace('\n', "\r\n"),
        good.replace("&amp;", "&#38;"),
        good.replace("&amp;", "&"),
        good.replace("Valid", "<B>Valid</B>"),
        good.replace("<H3>", "<H3 ADD_DATE=\"1\">"),
        good.replace("</H3>\n<DL><p>\n", "</H3>\n"),
        good.trim_end_matches('\n').to_owned(),
        format!("{good}\n"),
        document("<SCRIPT></SCRIPT>\n"),
        document("<DL><p>\n</DL><p>\n"),
    ] {
        assert_eq!(
            refusal(bytes.as_bytes()),
            Some(ImportError::UnsupportedFormat)
        );
    }
    assert_eq!(refusal(&[0xff]), Some(ImportError::InvalidUtf8));
}

#[test]
fn urls_and_controls_use_the_existing_export_admission_policy() {
    for url in [
        "https://user:test@example.invalid/",
        "https://@example.invalid/",
        "file:///not-a-fixture",
        "javascript:0",
        "https://example.invalid/path with spaces",
        "https://example.invalid\\bad",
    ] {
        let source = document(&format!("<DT><A HREF=\"{url}\">Safe</A>\n"));
        assert_eq!(
            refusal(source.as_bytes()),
            Some(ImportError::UnsupportedContents)
        );
    }
    let control = document("<DT><A HREF=\"https://example.invalid/\">bad\tname</A>\n");
    assert_eq!(
        refusal(control.as_bytes()),
        Some(ImportError::UnsupportedContents)
    );
}

#[test]
fn admission_limits_private_bytes_rows_depth_and_decoded_fields() {
    let oversized = vec![0xff; MAX_EXPORT_BYTES + 1];
    assert_eq!(
        parse_symul_bookmarks(BookmarkScope::Private, &oversized).err(),
        Some(ImportError::PrivateScope)
    );
    assert_eq!(refusal(&oversized), Some(ImportError::InputTooLarge));

    let row = "<DT><A HREF=\"https://example.invalid/\">One</A>\n";
    let enough = document(&row.repeat(MAX_ENTRIES));
    assert_eq!(
        parse_symul_bookmarks(REGULAR, enough.as_bytes())
            .unwrap()
            .link_count(),
        MAX_ENTRIES
    );
    assert_eq!(
        refusal(document(&row.repeat(MAX_ENTRIES + 1)).as_bytes()),
        Some(ImportError::TooManyEntries)
    );

    let folder = "<DT><H3>Nested</H3>\n<DL><p>\n";
    let allowed = document(&format!(
        "{}{}",
        folder.repeat(MAX_DEPTH + 1),
        CLOSE.repeat(MAX_DEPTH + 1)
    ));
    assert_eq!(
        parse_symul_bookmarks(REGULAR, allowed.as_bytes())
            .unwrap()
            .folder_count(),
        MAX_DEPTH + 1
    );
    let too_deep = document(&format!(
        "{}{row}{}",
        folder.repeat(MAX_DEPTH + 1),
        CLOSE.repeat(MAX_DEPTH + 1)
    ));
    assert_eq!(refusal(too_deep.as_bytes()), Some(ImportError::TooDeep));

    let large_field = |n: usize| {
        document(&format!(
            "<DT><A HREF=\"https://example.invalid/\">{}</A>\n",
            "&amp;".repeat(n)
        ))
    };
    assert!(parse_symul_bookmarks(REGULAR, large_field(MAX_FIELD_BYTES).as_bytes()).is_ok());
    assert_eq!(
        refusal(large_field(MAX_FIELD_BYTES + 1).as_bytes()),
        Some(ImportError::UnsupportedContents)
    );
}
