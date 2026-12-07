use std::num::NonZeroU64;

use symul_content_primitives::{
    reader_article::ArticleError,
    reader_preferences::{
        LineLength, PageColor, ReaderPreferences, TextSize, Typeface, WindowContrast,
    },
    reader_view::{
        READER_ROUTE, ReaderDocument, ReaderError, ReaderGrant, ReaderRefusal, ReaderRequest,
        ReaderTicket, ReaderViewer,
    },
};

fn id(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}

fn request() -> ReaderRequest<'static> {
    ReaderRequest {
        ticket: ReaderTicket {
            viewer: ReaderViewer {
                window: id(10),
                tab: id(11),
                browser: id(12),
                document: id(13),
            },
            request: id(14),
        },
        target: READER_ROUTE,
        method: "GET",
        main_frame: true,
        navigation: true,
        download: false,
        redirect: false,
    }
}

fn render(
    title: &str,
    paragraphs: &[&str],
    preferences: ReaderPreferences,
    contrast: WindowContrast,
) -> String {
    let request = request();
    let document = ReaderDocument::from_text(title, paragraphs, preferences, contrast).unwrap();
    let response = ReaderGrant::new(request.ticket, document)
        .take(&request)
        .unwrap();
    String::from_utf8(response.body().to_owned()).unwrap()
}

#[test]
fn real_document_keeps_markup_urls_and_rtl_text_in_plain_text_nodes() {
    let html = render(
        "<img src=https://example.invalid/photo>",
        &[
            "A & B \"quotes\" 'quote'",
            "<script>alert(1)</script><form action=https://example.invalid/>",
            "العربية\n日本語",
        ],
        ReaderPreferences::default(),
        WindowContrast::Light,
    );
    assert!(html.contains("<title>Reader | Symul</title>"));
    assert!(html.contains(
        "<h1 id=\"title\" dir=\"auto\">&lt;img src=https://example.invalid/photo&gt;</h1>"
    ));
    assert!(html.contains("<p dir=\"auto\">A &amp; B &quot;quotes&quot; &#39;quote&#39;</p>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("&lt;form action=https://example.invalid/&gt;"));
    assert!(html.contains("<p dir=\"auto\">العربية\n日本語</p>"));
    for disallowed in ["<img", "<script", "<form", "<a ", "<iframe", "url("] {
        assert!(!html.contains(disallowed), "{disallowed}");
    }
}

#[test]
fn rendering_applies_typed_preferences_without_modifying_automatic_choice() {
    let prefs = ReaderPreferences {
        typeface: Typeface::Serif,
        size: TextSize::Maximum,
        line_length: LineLength::Short,
        page_color: PageColor::FollowWindow,
    };
    let light = render("Title", &["Paragraph"], prefs, WindowContrast::Light);
    let dark = render("Title", &["Paragraph"], prefs, WindowContrast::Dark);
    assert!(light.contains("color-scheme:light; background:#ffffff; color:#1b1d22;"));
    assert!(dark.contains("color-scheme:dark; background:#1b1d22; color:#f1f0ed;"));
    for html in [&light, &dark] {
        assert!(html.contains("font:24px/1.62 Georgia,serif"));
        assert!(html.contains("max-inline-size:min(34em,100%)"));
        assert!(html.contains("overflow-wrap:anywhere"));
    }
    let warm = render(
        "Title",
        &["Paragraph"],
        ReaderPreferences {
            page_color: PageColor::WarmPaper,
            ..prefs
        },
        WindowContrast::Dark,
    );
    assert!(warm.contains("background:#f6edda; color:#392c23;"));
    assert_eq!(prefs.page_color, PageColor::FollowWindow);
}

#[test]
fn admission_rejects_dangerous_or_large_inputs_before_rendering() {
    assert!(matches!(
        ReaderDocument::from_text(
            "A\u{202e}B",
            &["Content"],
            ReaderPreferences::default(),
            WindowContrast::Light,
        ),
        Err(ReaderError::Article(ArticleError::ForbiddenTitleCharacter))
    ));
    let giant = "x".repeat(2_049);
    assert!(matches!(
        ReaderDocument::from_text(
            "Title",
            &[giant.as_str()],
            ReaderPreferences::default(),
            WindowContrast::Light,
        ),
        Err(ReaderError::Article(ArticleError::ParagraphTooLong(0)))
    ));
}

#[test]
fn escape_expansion_remains_bounded_even_at_the_full_input_budget() {
    let title = "\"".repeat(256);
    let full = "\"".repeat(2_048);
    let rest = "\"".repeat(1_792);
    let mut paragraphs = vec![full.as_str(); 15];
    paragraphs.push(rest.as_str());
    let html = render(
        &title,
        &paragraphs,
        ReaderPreferences::default(),
        WindowContrast::Light,
    );
    assert_eq!(html.matches("&quot;").count(), 32_768);
    assert!(html.len() <= 200 * 1024);
}

#[test]
fn only_original_exact_main_request_can_take_the_body_once() {
    let exact = request();
    let document = ReaderDocument::from_text(
        "Title",
        &["The unique synthetic payload."],
        ReaderPreferences::default(),
        WindowContrast::Dark,
    )
    .unwrap();
    let mut grant = ReaderGrant::new(exact.ticket, document);

    for wrong in [
        ReaderRequest {
            target: "https://reader.invalid/view/document",
            ..request()
        },
        ReaderRequest {
            target: "symul-reader://view/document?other",
            ..request()
        },
        ReaderRequest {
            target: "symul-reader://view/document#other",
            ..request()
        },
        ReaderRequest {
            method: "POST",
            ..request()
        },
        ReaderRequest {
            main_frame: false,
            ..request()
        },
        ReaderRequest {
            navigation: false,
            ..request()
        },
        ReaderRequest {
            download: true,
            ..request()
        },
        ReaderRequest {
            redirect: true,
            ..request()
        },
    ] {
        assert!(matches!(
            grant.take(&wrong),
            Err(ReaderRefusal::NotThisRequest)
        ));
    }
    for index in 0..5 {
        let mut wrong = request();
        match index {
            0 => wrong.ticket.viewer.window = id(21),
            1 => wrong.ticket.viewer.tab = id(22),
            2 => wrong.ticket.viewer.browser = id(23),
            3 => wrong.ticket.viewer.document = id(24),
            _ => wrong.ticket.request = id(25),
        }
        assert!(matches!(
            grant.take(&wrong),
            Err(ReaderRefusal::NotThisRequest)
        ));
    }
    let response = grant.take(&exact).unwrap();
    assert!(
        std::str::from_utf8(response.body())
            .unwrap()
            .contains("The unique synthetic payload.")
    );
    let headers = response.headers();
    assert!(headers.contains(&("Content-Type", "text/html; charset=utf-8")));
    assert!(headers.contains(&("Cache-Control", "no-store")));
    assert!(headers.contains(&("X-Content-Type-Options", "nosniff")));
    assert!(headers.contains(&("Referrer-Policy", "no-referrer")));
    let csp = headers
        .iter()
        .find(|(key, _)| *key == "Content-Security-Policy")
        .unwrap()
        .1;
    for directive in [
        "sandbox",
        "default-src 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(
            csp.split(';').any(|entry| entry.trim() == directive),
            "{directive}"
        );
    }
    assert!(!csp.contains("allow-scripts"));
    assert!(matches!(
        grant.take(&exact),
        Err(ReaderRefusal::SpentOrRevoked)
    ));
}

#[test]
fn a_revoked_even_exact_request_cannot_read_any_payload() {
    let exact = request();
    let document = ReaderDocument::from_text(
        "Revoked",
        &["No body leaves after revocation."],
        ReaderPreferences::default(),
        WindowContrast::Light,
    )
    .unwrap();
    let mut grant = ReaderGrant::new(exact.ticket, document);
    grant.revoke();
    grant.revoke();
    assert!(matches!(
        grant.take(&exact),
        Err(ReaderRefusal::SpentOrRevoked)
    ));
}
