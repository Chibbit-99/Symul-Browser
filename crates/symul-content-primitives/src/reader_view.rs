//! An offline Reader document and one-shot response boundary for supplied text.
//!
//! No collection, browser registration, persistence, or navigation occurs here.
//! A native caller must authenticate its one dedicated viewer before delivering
//! the response. Untrusted callback data alone is not an ownership receipt.

use std::{
    fmt::{self, Write},
    num::NonZeroU64,
};

use crate::{
    reader_article::{ArticleError, ReaderArticle},
    reader_preferences::{
        LineLength, ReaderPreferences, ResolvedPageColor, TextSize, Typeface, WindowContrast,
    },
};

/// A non-network application route for a future isolated native handler.
/// Never pass this to ordinary address submission or resolve it as HTTP.
pub const READER_ROUTE: &str = "symul-reader://view/document";

const MAX_HTML_BYTES: usize = 200 * 1024;
const CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
const RESPONSE_CSP: &str = concat!(
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; ",
    "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReaderError {
    Article(ArticleError),
    OutputLimit,
}

/// Owned bounded HTML. It deliberately has no Debug, Clone, URL, or title
/// accessor so callers do not accidentally disclose the supplied text.
pub struct ReaderDocument {
    html: String,
}

struct BoundedHtml(String);

impl Write for BoundedHtml {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.0.len().saturating_add(text.len()) > MAX_HTML_BYTES {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

impl ReaderDocument {
    /// Render only already supplied UTF-8 strings, never site markup or bytes.
    pub fn from_text(
        title: &str,
        paragraphs: &[&str],
        preferences: ReaderPreferences,
        contrast: WindowContrast,
    ) -> Result<Self, ReaderError> {
        let article = ReaderArticle::admit(title, paragraphs).map_err(ReaderError::Article)?;
        let mut html = BoundedHtml(String::with_capacity(2_048));
        write_document(&mut html, &article, preferences, contrast)
            .map_err(|_| ReaderError::OutputLimit)?;
        Ok(Self { html: html.0 })
    }
}

fn write_document(
    html: &mut BoundedHtml,
    article: &ReaderArticle<'_>,
    preferences: ReaderPreferences,
    contrast: WindowContrast,
) -> fmt::Result {
    let family = match preferences.typeface {
        Typeface::SansSerif => "system-ui,sans-serif",
        Typeface::Serif => "Georgia,serif",
    };
    let size = match preferences.size {
        TextSize::Reduced => "15px",
        TextSize::Regular => "17px",
        TextSize::Increased => "20px",
        TextSize::Maximum => "24px",
    };
    let measure = match preferences.line_length {
        LineLength::Short => "34em",
        LineLength::Regular => "44em",
        LineLength::Long => "54em",
    };
    let (scheme, background, foreground) = match preferences.resolved_page_color(contrast) {
        ResolvedPageColor::Daylight => ("light", "#ffffff", "#1b1d22"),
        ResolvedPageColor::LowLight => ("dark", "#1b1d22", "#f1f0ed"),
        ResolvedPageColor::WarmPaper => ("light", "#f6edda", "#392c23"),
    };
    // All interpolation outside text nodes comes from the fixed choices above.
    // Keep the OS/tab title generic, not a projection of untrusted input.
    write!(
        html,
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="{CSP}">
<title>Reader | Symul</title>
<style>
:root {{ color-scheme:{scheme}; background:{background}; color:{foreground}; }}
body {{ margin:0; font:{size}/1.62 {family}; }}
main {{ max-inline-size:min({measure},100%); margin-inline:auto; padding:clamp(1rem,5vw,3rem); box-sizing:border-box; }}
h1 {{ margin-block:0 1.1rem; font-size:1.7em; line-height:1.24; overflow-wrap:anywhere; }}
p {{ margin-block:0 1.1rem; overflow-wrap:anywhere; white-space:pre-wrap; }}
</style>
</head>
<body>
<main><article aria-labelledby="title"><h1 id="title" dir="auto">{}</h1>"#,
        article.title_text()
    )?;
    for paragraph in article.paragraph_text() {
        write!(html, r#"<p dir="auto">{paragraph}</p>"#)?;
    }
    html.write_str("</article></main></body></html>")
}

/// Native identities supplied by a trusted, exact mounted viewer.
/// Browser and document generations must not be synthesized from a URL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReaderViewer {
    pub window: NonZeroU64,
    pub tab: NonZeroU64,
    pub browser: NonZeroU64,
    pub document: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReaderTicket {
    pub viewer: ReaderViewer,
    pub request: NonZeroU64,
}

pub struct ReaderRequest<'a> {
    pub ticket: ReaderTicket,
    pub target: &'a str,
    pub method: &'a str,
    pub main_frame: bool,
    pub navigation: bool,
    pub download: bool,
    pub redirect: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReaderRefusal {
    NotThisRequest,
    SpentOrRevoked,
}

/// Consume once; the native adapter must keep only one live grant per viewer
/// and revoke/drop it on source invalidation, close, or an unexpected mount.
pub struct ReaderGrant {
    ticket: ReaderTicket,
    pending: Option<ReaderDocument>,
}

/// The bounded local body and fixed no-store/no-external capabilities.
/// A refused request must be cancelled, never delegated to a network loader.
pub struct ReaderResponse(ReaderDocument);

impl ReaderGrant {
    #[must_use]
    pub fn new(ticket: ReaderTicket, document: ReaderDocument) -> Self {
        Self {
            ticket,
            pending: Some(document),
        }
    }

    pub fn revoke(&mut self) {
        drop(self.pending.take());
    }

    pub fn take(&mut self, request: &ReaderRequest<'_>) -> Result<ReaderResponse, ReaderRefusal> {
        if self.ticket != request.ticket
            || request.target != READER_ROUTE
            || request.method != "GET"
            || !request.main_frame
            || !request.navigation
            || request.download
            || request.redirect
        {
            return Err(ReaderRefusal::NotThisRequest);
        }
        self.pending
            .take()
            .map(ReaderResponse)
            .ok_or(ReaderRefusal::SpentOrRevoked)
    }
}

impl ReaderResponse {
    pub fn headers(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Content-Type", "text/html; charset=utf-8"),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Content-Security-Policy", RESPONSE_CSP),
            ("Referrer-Policy", "no-referrer"),
        ]
    }

    pub fn body(&self) -> &[u8] {
        self.0.html.as_bytes()
    }
}
