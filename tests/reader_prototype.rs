//! A standalone, test-only Reader prototype: it renders an already-supplied
//! synthetic article under the four portable Reader preferences, as a pure
//! function of its inputs.
//!
//! The prototype is inert by construction — no browser wiring, no extraction
//! from live pages, no profile persistence, and no private-session use. It is
//! not Symul's native Reader and satisfies none of the four acceptance
//! scenarios; those placeholders stay skipped in `tests/reader_acceptance.rs`.
//!
//! Dot's `reader_preferences` model is compiled in verbatim through `#[path]`
//! (the same pattern `session_site_policy` uses for `eligible_site`): this
//! prototype consumes the model and must never grow a competing copy of it.

// Dot's model, verbatim. Only the value-level preference API is exercised
// here; the update/owner surface (readers, patches) stays intentionally
// unused until native Reader work needs it.
#[allow(dead_code)]
#[path = "../crates/symul-content-primitives/src/reader_preferences.rs"]
mod reader_preferences;

use reader_preferences::{
    LineLength, PageColor, ProfileReader, ReaderPreferences, ResolvedPageColor, TextSize, Typeface,
    WindowContrast,
};

/// The strict CSP Symul already puts on generated documents (see
/// `src/launch.rs`); the prototype renders under the same isolation and
/// never emits scripting.
const READER_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/// The already-supplied synthetic article: plain structured text handed to
/// the prototype by its caller — never scraped out of a live page.
struct SyntheticArticle {
    title: &'static str,
    paragraphs: &'static [&'static str],
}

fn sample_article() -> SyntheticArticle {
    SyntheticArticle {
        title: "Notes on steady work",
        paragraphs: &[
            "A quiet workshop keeps its rhythm: tools return to their hooks before the \
             next task begins.",
            "A reading surface deserves the same discipline: supply the text, choose \
             the look, render once.",
            "Raw markup stays literal: <em>emphasis</em>, \"quotes\", and an ampersand \
             & nothing else.",
        ],
    }
}

/// The prototype: an in-memory preference owner plus a pure render step. It
/// holds no document, no window, and no persistence — `render` only reads
/// `self` and returns a fresh string on every call.
struct ReaderPrototype {
    profile: ProfileReader,
}

impl ReaderPrototype {
    fn new(preferences: ReaderPreferences) -> Self {
        Self {
            profile: ProfileReader::from_snapshot(preferences),
        }
    }

    fn preferences(&self) -> ReaderPreferences {
        self.profile.snapshot()
    }

    /// Renders the supplied article with the stored preferences applied. The
    /// environment's contrast only resolves `FollowWindow`; it never changes
    /// the declared choice.
    fn render(&self, article: &SyntheticArticle, window: WindowContrast) -> String {
        let preferences = self.preferences();
        let typeface = typeface_marker(preferences.typeface);
        let size = size_marker(preferences.size);
        let font_size = font_size_value(preferences.size);
        let line_length = line_length_marker(preferences.line_length);
        let measure = measure_value(preferences.line_length);
        let page_color = page_color_marker(preferences.page_color);
        let resolved = preferences.resolved_page_color(window);
        let resolved_color = resolved_marker(resolved);
        let (background, foreground, scheme) = color_pair(resolved);
        let title = escape_html(article.title);
        let paragraphs: String = article
            .paragraphs
            .iter()
            .map(|paragraph| format!("      <p>{}</p>\n", escape_html(paragraph)))
            .collect();

        format!(
            r#"<!doctype html>
<html lang="en" data-reader-typeface="{typeface}" data-reader-size="{size}" data-reader-line-length="{line_length}" data-reader-page-color="{page_color}" data-reader-resolved-color="{resolved_color}">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <meta http-equiv="Content-Security-Policy" content="{READER_CSP}">
    <title>{title}</title>
    <style>
      :root {{
        color-scheme: {scheme};
        --reader-typeface: {typeface};
        --reader-font-size: {font_size};
        --reader-measure: {measure};
        --reader-background: {background};
        --reader-foreground: {foreground};
      }}
      body {{
        margin: 0;
        padding: 2rem 1.25rem;
        background: var(--reader-background);
        color: var(--reader-foreground);
        font-family: var(--reader-typeface);
        font-size: var(--reader-font-size);
        line-height: 1.6;
      }}
      article {{
        max-width: var(--reader-measure);
        margin: 0 auto;
      }}
      h1 {{
        font-size: 1.5em;
        line-height: 1.25;
        margin: 0 0 0.75em;
      }}
      p {{
        margin: 0 0 1em;
      }}
    </style>
  </head>
  <body>
    <article>
      <h1>{title}</h1>
{paragraphs}    </article>
  </body>
</html>
"#
        )
    }
}

fn typeface_marker(typeface: Typeface) -> &'static str {
    match typeface {
        Typeface::SansSerif => "sans-serif",
        Typeface::Serif => "serif",
    }
}

fn size_marker(size: TextSize) -> &'static str {
    match size {
        TextSize::Reduced => "reduced",
        TextSize::Regular => "regular",
        TextSize::Increased => "increased",
        TextSize::Maximum => "maximum",
    }
}

fn font_size_value(size: TextSize) -> &'static str {
    match size {
        TextSize::Reduced => "15px",
        TextSize::Regular => "17px",
        TextSize::Increased => "19px",
        TextSize::Maximum => "22px",
    }
}

fn line_length_marker(line_length: LineLength) -> &'static str {
    match line_length {
        LineLength::Short => "short",
        LineLength::Regular => "regular",
        LineLength::Long => "long",
    }
}

fn measure_value(line_length: LineLength) -> &'static str {
    match line_length {
        LineLength::Short => "34em",
        LineLength::Regular => "44em",
        LineLength::Long => "56em",
    }
}

fn page_color_marker(page_color: PageColor) -> &'static str {
    match page_color {
        PageColor::FollowWindow => "follow-window",
        PageColor::Daylight => "daylight",
        PageColor::LowLight => "low-light",
        PageColor::WarmPaper => "warm-paper",
    }
}

fn resolved_marker(resolved: ResolvedPageColor) -> &'static str {
    match resolved {
        ResolvedPageColor::Daylight => "daylight",
        ResolvedPageColor::LowLight => "low-light",
        ResolvedPageColor::WarmPaper => "warm-paper",
    }
}

fn color_pair(resolved: ResolvedPageColor) -> (&'static str, &'static str, &'static str) {
    match resolved {
        ResolvedPageColor::Daylight => ("#ffffff", "#1b1d22", "light"),
        ResolvedPageColor::LowLight => ("#15171c", "#d9dce3", "dark"),
        ResolvedPageColor::WarmPaper => ("#f6efe2", "#3b3327", "light"),
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attribute(rendered: &str, name: &str) -> String {
    let needle = format!("{name}=\"");
    let start = rendered
        .find(&needle)
        .unwrap_or_else(|| panic!("missing attribute {name}"));
    let rest = &rendered[start + needle.len()..];
    let end = rest
        .find('"')
        .unwrap_or_else(|| panic!("unterminated attribute {name}"));
    rest[..end].to_string()
}

fn css_variable(rendered: &str, name: &str) -> String {
    let needle = format!("--{name}: ");
    let start = rendered
        .find(&needle)
        .unwrap_or_else(|| panic!("missing CSS variable {name}"));
    let rest = &rendered[start + needle.len()..];
    let end = rest
        .find(';')
        .unwrap_or_else(|| panic!("unterminated CSS variable {name}"));
    rest[..end].to_string()
}

#[test]
fn the_supplied_article_is_rendered_as_escaped_text_under_the_strict_reader_csp() {
    let rendered = ReaderPrototype::new(ReaderPreferences::default())
        .render(&sample_article(), WindowContrast::Light);

    assert!(rendered.contains("<title>Notes on steady work</title>"));
    assert!(rendered.contains("<h1>Notes on steady work</h1>"));
    assert_eq!(rendered.matches("<p>").count(), 3);
    assert!(rendered.contains("tools return to their hooks before the next task begins"));

    // Supplied markup stays literal text: it never becomes live markup.
    assert!(rendered.contains("&lt;em&gt;emphasis&lt;/em&gt;"));
    assert!(rendered.contains("&quot;quotes&quot;, and an ampersand &amp; nothing else."));
    assert!(!rendered.contains("<em>"));
    assert!(!rendered.contains("<script"));

    // Isolation: the strict CSP is declared and nothing can be referenced.
    let csp_meta = format!(r#"<meta http-equiv="Content-Security-Policy" content="{READER_CSP}">"#);
    assert!(rendered.contains(&csp_meta));
    assert!(!rendered.contains("href="));
    assert!(!rendered.contains("src="));
}

#[test]
fn built_in_preferences_render_the_default_axes_with_light_resolution() {
    let rendered = ReaderPrototype::new(ReaderPreferences::default())
        .render(&sample_article(), WindowContrast::Light);

    assert_eq!(attribute(&rendered, "data-reader-typeface"), "sans-serif");
    assert_eq!(attribute(&rendered, "data-reader-size"), "regular");
    assert_eq!(attribute(&rendered, "data-reader-line-length"), "regular");
    assert_eq!(
        attribute(&rendered, "data-reader-page-color"),
        "follow-window"
    );
    assert_eq!(
        attribute(&rendered, "data-reader-resolved-color"),
        "daylight"
    );
    assert_eq!(css_variable(&rendered, "reader-typeface"), "sans-serif");
    assert_eq!(css_variable(&rendered, "reader-font-size"), "17px");
    assert_eq!(css_variable(&rendered, "reader-measure"), "44em");
    assert_eq!(css_variable(&rendered, "reader-background"), "#ffffff");
    assert_eq!(css_variable(&rendered, "reader-foreground"), "#1b1d22");
}

#[test]
fn the_typeface_axis_changes_only_the_declared_family_and_the_applied_font() {
    let preferences = ReaderPreferences {
        typeface: Typeface::Serif,
        ..ReaderPreferences::default()
    };
    let rendered =
        ReaderPrototype::new(preferences).render(&sample_article(), WindowContrast::Light);

    assert_eq!(attribute(&rendered, "data-reader-typeface"), "serif");
    assert_eq!(css_variable(&rendered, "reader-typeface"), "serif");

    // The other three axes are untouched.
    assert_eq!(attribute(&rendered, "data-reader-size"), "regular");
    assert_eq!(attribute(&rendered, "data-reader-line-length"), "regular");
    assert_eq!(
        attribute(&rendered, "data-reader-page-color"),
        "follow-window"
    );
    assert_eq!(
        attribute(&rendered, "data-reader-resolved-color"),
        "daylight"
    );
}

#[test]
fn the_size_axis_steps_the_applied_font_size_for_every_value() {
    let article = sample_article();
    for (size, marker, font_size) in [
        (TextSize::Reduced, "reduced", "15px"),
        (TextSize::Regular, "regular", "17px"),
        (TextSize::Increased, "increased", "19px"),
        (TextSize::Maximum, "maximum", "22px"),
    ] {
        let preferences = ReaderPreferences {
            size,
            ..ReaderPreferences::default()
        };
        let rendered = ReaderPrototype::new(preferences).render(&article, WindowContrast::Light);

        assert_eq!(attribute(&rendered, "data-reader-size"), marker);
        assert_eq!(css_variable(&rendered, "reader-font-size"), font_size);

        // The other three axes are untouched.
        assert_eq!(attribute(&rendered, "data-reader-typeface"), "sans-serif");
        assert_eq!(attribute(&rendered, "data-reader-line-length"), "regular");
        assert_eq!(
            attribute(&rendered, "data-reader-page-color"),
            "follow-window"
        );
    }
}

#[test]
fn the_line_length_axis_steps_the_applied_measure_for_every_value() {
    let article = sample_article();
    for (line_length, marker, measure) in [
        (LineLength::Short, "short", "34em"),
        (LineLength::Regular, "regular", "44em"),
        (LineLength::Long, "long", "56em"),
    ] {
        let preferences = ReaderPreferences {
            line_length,
            ..ReaderPreferences::default()
        };
        let rendered = ReaderPrototype::new(preferences).render(&article, WindowContrast::Light);

        assert_eq!(attribute(&rendered, "data-reader-line-length"), marker);
        assert_eq!(css_variable(&rendered, "reader-measure"), measure);

        // The other three axes are untouched.
        assert_eq!(attribute(&rendered, "data-reader-typeface"), "sans-serif");
        assert_eq!(attribute(&rendered, "data-reader-size"), "regular");
        assert_eq!(
            attribute(&rendered, "data-reader-page-color"),
            "follow-window"
        );
    }
}

#[test]
fn explicit_page_colors_render_their_own_pair_whatever_the_window_contrast() {
    let article = sample_article();
    for window in [WindowContrast::Light, WindowContrast::Dark] {
        for (page_color, marker, background, foreground) in [
            (PageColor::Daylight, "daylight", "#ffffff", "#1b1d22"),
            (PageColor::LowLight, "low-light", "#15171c", "#d9dce3"),
            (PageColor::WarmPaper, "warm-paper", "#f6efe2", "#3b3327"),
        ] {
            let preferences = ReaderPreferences {
                page_color,
                ..ReaderPreferences::default()
            };
            let rendered = ReaderPrototype::new(preferences).render(&article, window);

            // An explicit choice ignores the environment's contrast.
            assert_eq!(attribute(&rendered, "data-reader-page-color"), marker);
            assert_eq!(attribute(&rendered, "data-reader-resolved-color"), marker);
            assert_eq!(css_variable(&rendered, "reader-background"), background);
            assert_eq!(css_variable(&rendered, "reader-foreground"), foreground);

            // The other three axes are untouched.
            assert_eq!(attribute(&rendered, "data-reader-typeface"), "sans-serif");
            assert_eq!(attribute(&rendered, "data-reader-size"), "regular");
            assert_eq!(attribute(&rendered, "data-reader-line-length"), "regular");
        }
    }
}

#[test]
fn follow_window_resolves_from_the_supplied_window_contrast_without_changing_the_choice() {
    let article = sample_article();
    for (window, resolved, background, foreground) in [
        (WindowContrast::Light, "daylight", "#ffffff", "#1b1d22"),
        (WindowContrast::Dark, "low-light", "#15171c", "#d9dce3"),
    ] {
        let rendered = ReaderPrototype::new(ReaderPreferences::default()).render(&article, window);

        assert_eq!(
            attribute(&rendered, "data-reader-page-color"),
            "follow-window"
        );
        assert_eq!(attribute(&rendered, "data-reader-resolved-color"), resolved);
        assert_eq!(css_variable(&rendered, "reader-background"), background);
        assert_eq!(css_variable(&rendered, "reader-foreground"), foreground);
    }
}

#[test]
fn render_is_a_pure_function_that_never_mutates_the_stored_preferences() {
    let article = sample_article();
    let preferences = ReaderPreferences {
        typeface: Typeface::Serif,
        size: TextSize::Increased,
        ..ReaderPreferences::default()
    };
    let prototype = ReaderPrototype::new(preferences);
    let before = prototype.preferences();

    let first = prototype.render(&article, WindowContrast::Light);
    let second = prototype.render(&article, WindowContrast::Light);
    assert_eq!(first, second);
    assert_eq!(prototype.preferences(), before);
    assert_eq!(prototype.preferences(), preferences);

    // Swapping the supplied article changes the body, never the look.
    let other = SyntheticArticle {
        title: "Second article",
        paragraphs: &["Different words entirely."],
    };
    let rerendered = prototype.render(&other, WindowContrast::Light);
    assert_ne!(first, rerendered);
    assert!(rerendered.contains("<h1>Second article</h1>"));
    assert_eq!(
        attribute(&rerendered, "data-reader-typeface"),
        attribute(&first, "data-reader-typeface")
    );
    assert_eq!(
        attribute(&rerendered, "data-reader-size"),
        attribute(&first, "data-reader-size")
    );
    assert_eq!(
        css_variable(&rerendered, "reader-background"),
        css_variable(&first, "reader-background")
    );
}
