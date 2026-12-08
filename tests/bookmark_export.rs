use symul::{
    bookmark_export::{
        ExportEntry, ExportError, MAX_EXPORT_BYTES, MAX_FIELD_BYTES, export_bookmarks,
    },
    library_session::BookmarkScope::{Private, Regular},
};
use symul_library_model::bookmark_tree::{BookmarkId, FolderId, InvalidTree, MAX_ENTRIES};

fn folder(id: u64, parent: Option<u64>, order: u32, title: &str) -> ExportEntry<'_> {
    ExportEntry::Folder {
        id: FolderId(id),
        parent: parent.map(FolderId),
        order,
        title,
    }
}

fn link<'a>(
    id: u64,
    parent: Option<u64>,
    order: u32,
    title: &'a str,
    address: &'a str,
) -> ExportEntry<'a> {
    ExportEntry::Link {
        id: BookmarkId(id),
        parent: parent.map(FolderId),
        order,
        title,
        address,
    }
}

#[test]
fn mixed_siblings_nested_folders_and_empty_folders_are_stable() {
    let entries = [
        link(2, Some(7), 1, "After", "https://after.example/"),
        folder(8, Some(7), 0, "Empty"),
        link(7, None, 0, "First", "https://first.example/"),
        folder(7, None, 1, "Notes & practice"),
        link(12, None, 2, "Last", "http://127.0.0.1:8080/"),
    ];
    let expected = concat!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n",
        "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n",
        "<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        "<DT><A HREF=\"https://first.example/\">First</A>\n",
        "<DT><H3>Notes &amp; practice</H3>\n<DL><p>\n",
        "<DT><H3>Empty</H3>\n<DL><p>\n</DL><p>\n",
        "<DT><A HREF=\"https://after.example/\">After</A>\n",
        "</DL><p>\n",
        "<DT><A HREF=\"http://127.0.0.1:8080/\">Last</A>\n",
        "</DL><p>\n",
    );
    assert_eq!(export_bookmarks(Regular, &entries).unwrap(), expected);
    let reversed = entries.into_iter().rev().collect::<Vec<_>>();
    assert_eq!(export_bookmarks(Regular, &reversed).unwrap(), expected);
}

#[test]
fn text_and_attribute_data_are_escaped_including_entity_lookalikes() {
    let entries = [
        folder(1, None, 0, "日本 & café </H3><script>alert(0)</script>"),
        link(
            1,
            Some(1),
            0,
            "«notes» ' &amp; \" </A>",
            "https://ideas.example/?q=\"<&n=%26#keep",
        ),
    ];
    let output = export_bookmarks(Regular, &entries).unwrap();
    assert!(
        output
            .contains("<H3>日本 &amp; café &lt;/H3&gt;&lt;script&gt;alert(0)&lt;/script&gt;</H3>")
    );
    assert!(output.contains(concat!(
        "<A HREF=\"https://ideas.example/?q=&quot;&lt;&amp;n=%26#keep\">",
        "«notes» &#39; &amp;amp; &quot; &lt;/A&gt;</A>",
    )));
    assert!(!output.contains("<script>"));
    assert_eq!(output.matches(" HREF=").count(), 1);
}

#[test]
fn bad_or_credentialed_addresses_reject_the_entire_result() {
    for address in [
        "javascript:alert(1)",
        "data:text/html,%3Cscript%3E",
        "file:///etc/passwd",
        "//example.com/",
        "https:///example.com/",
        "https://user:token@example.com/",
        "https://@example.com/",
        "https://example.com\\@another.example/",
        "https://example.com:99999/",
        "https://[::1",
        "https://example.com/\n",
        "https://example.com/ ",
    ] {
        assert_eq!(
            export_bookmarks(
                Regular,
                &[
                    link(1, None, 0, "Good", "https://good.example/"),
                    link(2, None, 1, "Refused", address),
                ],
            ),
            Err(ExportError::InvalidAddress)
        );
    }
    // Once admitted, the exported address preserves its supplied path, query,
    // fragment, casing and port rather than using the parser's normalized URL.
    assert!(
        export_bookmarks(
            Regular,
            &[link(
                1,
                None,
                0,
                "",
                "HTTPS://Example.com:443/a%2Fb?x=1#Name"
            )]
        )
        .unwrap()
        .contains("HREF=\"HTTPS://Example.com:443/a%2Fb?x=1#Name\"")
    );
}

#[test]
fn private_wrong_tree_and_empty_regular_exports_are_distinct() {
    let orphan = [folder(1, Some(7), 0, "Orphan")];
    assert_eq!(
        export_bookmarks(Private, &orphan),
        Err(ExportError::PrivateScope)
    );
    assert!(matches!(
        export_bookmarks(Regular, &orphan),
        Err(ExportError::InvalidTree(InvalidTree::MissingParent { .. }))
    ));
    let too_many = vec![folder(1, None, 0, "Repeated"); MAX_ENTRIES + 1];
    assert_eq!(
        export_bookmarks(Regular, &too_many),
        Err(ExportError::InvalidTree(InvalidTree::TooManyEntries))
    );
    let empty = export_bookmarks(Regular, &[]).unwrap();
    assert!(empty.ends_with("<DL><p>\n</DL><p>\n"));
    assert!(!empty.contains("<DT>"));
}

#[test]
fn field_limits_and_entity_expansion_are_bounded() {
    let full = "&".repeat(MAX_FIELD_BYTES);
    let one = export_bookmarks(Regular, &[folder(1, None, 0, &full)]).unwrap();
    assert!(one.len() > MAX_FIELD_BYTES && one.len() <= MAX_EXPORT_BYTES);
    let mut at_limit = (0..12)
        .map(|id| folder(u64::from(id), None, id, &full))
        .collect::<Vec<_>>();
    at_limit.push(folder(12, None, 12, ""));
    let headroom = MAX_EXPORT_BYTES - export_bookmarks(Regular, &at_limit).unwrap().len();
    let fill = format!("{}{}", "&".repeat(headroom / 5), "a".repeat(headroom % 5));
    at_limit[12] = folder(12, None, 12, &fill);
    assert_eq!(
        export_bookmarks(Regular, &at_limit).unwrap().len(),
        MAX_EXPORT_BYTES
    );
    let beyond = format!("{fill}a");
    at_limit[12] = folder(12, None, 12, &beyond);
    assert_eq!(
        export_bookmarks(Regular, &at_limit),
        Err(ExportError::OutputTooLarge)
    );

    let oversized = "a".repeat(MAX_FIELD_BYTES + 1);
    assert_eq!(
        export_bookmarks(Regular, &[folder(1, None, 0, &oversized)]),
        Err(ExportError::InvalidTitle)
    );
    assert_eq!(
        export_bookmarks(Regular, &[folder(1, None, 0, "bad\rtitle")]),
        Err(ExportError::InvalidTitle)
    );
    assert_eq!(
        export_bookmarks(Regular, &[link(1, None, 0, "Big", &oversized)]),
        Err(ExportError::InvalidAddress)
    );
}
