//! The bounded trust boundary for already-supplied plain Reader text.
//!
//! This is not extraction, a document renderer, or an HTML sanitizer. An
//! admitted article exposes only escaped HTML text nodes. A future renderer
//! must place them only in fixed text elements, never in attributes, URLs,
//! style, scripts or markup syntax. No frame, origin or filesystem is read.

use std::fmt;

const MAX_TITLE_BYTES: usize = 256;
const MAX_PARAGRAPHS: usize = 64;
const MAX_PARAGRAPH_BYTES: usize = 2_048;
const MAX_ARTICLE_BYTES: usize = 32_768;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArticleError {
    EmptyTitle,
    TitleTooLong,
    ForbiddenTitleCharacter,
    EmptyArticle,
    TooManyParagraphs,
    EmptyParagraph(usize),
    ParagraphTooLong(usize),
    ForbiddenParagraphCharacter(usize),
    ArticleTooLong,
}

/// Borrowed title and paragraph text, shaped like the supplied Reader fixture.
/// Paragraph indices in validation errors are zero-based.
pub struct ReaderArticle<'a> {
    title: &'a str,
    paragraphs: &'a [&'a str],
}

impl<'a> ReaderArticle<'a> {
    pub fn admit(title: &'a str, paragraphs: &'a [&'a str]) -> Result<Self, ArticleError> {
        if title.len() > MAX_TITLE_BYTES {
            return Err(ArticleError::TitleTooLong);
        }
        if title.trim().is_empty() {
            return Err(ArticleError::EmptyTitle);
        }
        if title.chars().any(|character| forbidden(character, false)) {
            return Err(ArticleError::ForbiddenTitleCharacter);
        }
        if paragraphs.is_empty() {
            return Err(ArticleError::EmptyArticle);
        }
        if paragraphs.len() > MAX_PARAGRAPHS {
            return Err(ArticleError::TooManyParagraphs);
        }

        let mut total = title.len();
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if paragraph.len() > MAX_PARAGRAPH_BYTES {
                return Err(ArticleError::ParagraphTooLong(index));
            }
            total = total
                .checked_add(paragraph.len())
                .filter(|&bytes| bytes <= MAX_ARTICLE_BYTES)
                .ok_or(ArticleError::ArticleTooLong)?;
            if paragraph.trim().is_empty() {
                return Err(ArticleError::EmptyParagraph(index));
            }
            if paragraph
                .chars()
                .any(|character| forbidden(character, true))
            {
                return Err(ArticleError::ForbiddenParagraphCharacter(index));
            }
        }
        Ok(Self { title, paragraphs })
    }

    pub fn title_text(&self) -> EscapedText<'a> {
        EscapedText(self.title)
    }

    pub fn paragraph_text(&self) -> impl ExactSizeIterator<Item = EscapedText<'a>> + '_ {
        self.paragraphs.iter().copied().map(EscapedText)
    }
}

fn forbidden(character: char, paragraph: bool) -> bool {
    if matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    ) {
        // Keep control-based reordering out of the neutral text projection.
        // Ordinary right-to-left letters are still valid.
        return true;
    }
    if !paragraph && matches!(character, '\u{2028}' | '\u{2029}') {
        return true;
    }
    character.is_control() && !(paragraph && matches!(character, '\t' | '\n' | '\r'))
}

/// Display this only inside a fixed HTML text node. There is intentionally no
/// raw text accessor and no markup, attribute, URL, CSS or JS rendering API.
pub struct EscapedText<'a>(&'a str);

impl fmt::Display for EscapedText<'_> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut start = 0;
        for (offset, character) in self.0.char_indices() {
            let escaped = match character {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&#39;",
                _ => continue,
            };
            output.write_str(&self.0[start..offset])?;
            output.write_str(escaped)?;
            // Each character handled above is exactly one UTF-8 byte.
            start = offset + 1;
        }
        output.write_str(&self.0[start..])
    }
}
