use symul_content_primitives::reader_article::{ArticleError, ReaderArticle};

fn reject(title: &str, paragraphs: &[&str], error: ArticleError) {
    assert!(matches!(
        ReaderArticle::admit(title, paragraphs),
        Err(actual) if actual == error
    ));
}

#[test]
fn the_fixture_shape_preserves_order_and_encodes_markup_as_literal_text() {
    let paragraphs = [
        "<img src=x onerror='bad()'>",
        "</p><script>alert(1)</script>&lt;already encoded&gt;",
        "普通の文 — مرحبا — 🦀",
    ];
    let article = ReaderArticle::admit("A & \"B\" </title>", &paragraphs).unwrap();
    assert_eq!(
        article.title_text().to_string(),
        "A &amp; &quot;B&quot; &lt;/title&gt;",
    );
    let text: Vec<_> = article
        .paragraph_text()
        .map(|line| line.to_string())
        .collect();
    assert_eq!(
        text,
        [
            "&lt;img src=x onerror=&#39;bad()&#39;&gt;",
            "&lt;/p&gt;&lt;script&gt;alert(1)&lt;/script&gt;&amp;lt;already encoded&amp;gt;",
            "普通の文 — مرحبا — 🦀",
        ],
    );
}

#[test]
fn rejects_missing_structure_not_only_a_missing_whole_document() {
    reject(" ", &["Body"], ArticleError::EmptyTitle);
    reject("Title", &[], ArticleError::EmptyArticle);
    reject(
        "Title",
        &["First", " \n\t"],
        ArticleError::EmptyParagraph(1),
    );
}

#[test]
fn admits_paragraph_tab_and_line_breaks_but_not_other_invisible_controls() {
    let article = ReaderArticle::admit("标题", &["一\t二\n三\r\n四"]).unwrap();
    assert_eq!(
        article.paragraph_text().next().unwrap().to_string(),
        "一\t二\n三\r\n四",
    );
    reject(
        "bad\nTitle",
        &["Body"],
        ArticleError::ForbiddenTitleCharacter,
    );
    reject(
        "bad\u{2028}Title",
        &["Body"],
        ArticleError::ForbiddenTitleCharacter,
    );
    for body in [
        "nul\0",
        "\u{0085}hidden",
        "mixed\u{202e}order",
        "mixed\u{2066}order",
    ] {
        reject(
            "Title",
            &["First", body],
            ArticleError::ForbiddenParagraphCharacter(1),
        );
    }
}

#[test]
fn title_and_paragraph_limits_measure_utf8_bytes() {
    let title = "é".repeat(128);
    assert!(ReaderArticle::admit(&title, &["Body"]).is_ok());
    reject(&(title + "é"), &["Body"], ArticleError::TitleTooLong);

    let body = "🦀".repeat(512);
    assert!(ReaderArticle::admit("Title", &[&body]).is_ok());
    reject(
        "Title",
        &[&(body + "🦀")],
        ArticleError::ParagraphTooLong(0),
    );
}

#[test]
fn independent_paragraph_count_and_combined_byte_limits_are_enforced() {
    let within_count = ["body"; 64];
    let article = ReaderArticle::admit("Title", &within_count).unwrap();
    assert_eq!(article.paragraph_text().len(), 64);
    reject("Title", &["body"; 65], ArticleError::TooManyParagraphs);

    let full = "a".repeat(2_048);
    let tail = "b".repeat(2_047);
    let mut paragraphs = vec![full.as_str(); 15];
    paragraphs.push(tail.as_str());
    assert!(ReaderArticle::admit("T", &paragraphs).is_ok());
    paragraphs[15] = full.as_str();
    reject("T", &paragraphs, ArticleError::ArticleTooLong);
}

#[test]
fn rendered_suffix_stays_bounded_and_never_passes_through_ampersands() {
    let paragraph = "\"".repeat(2_048);
    let paragraphs = [paragraph.as_str()];
    let article = ReaderArticle::admit("Example", &paragraphs).unwrap();
    let text = article.paragraph_text().next().unwrap().to_string();
    assert_eq!(text, "&quot;".repeat(2_048));
    assert_eq!(text.len(), 6 * paragraph.len());
}
