//! Pluggable syntax highlighting for fenced code blocks in `tuff-live`.

use std::ops::Range;

use gpui_kit::{rgb, Hsla};
pub use tuff_live_core::highlight::{tokenize_code_line, CodeToken, CodeTokenKind};

use crate::theme::LiveTheme;

/// A single highlighted UTF-8 byte range inside a projected code line.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeHighlightSpan {
    pub range: Range<usize>,
    pub color: Hsla,
    pub bold: bool,
    pub italic: bool,
}

/// Host-pluggable line highlighter for fenced code blocks (e.g. `syntect` or `tree-sitter`).
pub trait CodeHighlighter: Send + Sync {
    /// Highlight a single line of code written in `lang` (first info-string token).
    ///
    /// Returned ranges should be sorted, non-overlapping, and on UTF-8 char boundaries
    /// within `0..line.len()`.
    fn highlight_line(&self, lang: &str, line: &str) -> Vec<CodeHighlightSpan>;
}

/// Lightweight, zero-dependency tokenizer for common languages in fenced code blocks.
#[derive(Clone, Debug)]
pub struct BasicCodeHighlighter {
    pub keyword: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub number: Hsla,
    pub type_name: Hsla,
    pub macro_or_attr: Hsla,
}

impl BasicCodeHighlighter {
    /// Build a highlighter palette adapted to the lightness of `theme.background`.
    pub fn from_theme(theme: &LiveTheme) -> Self {
        if theme.background.l < 0.5 {
            // Dark theme palette
            Self {
                keyword: rgb(0xe0875a).into(),
                string: rgb(0xa6c48a).into(),
                comment: rgb(0x7c8279).into(),
                number: rgb(0xd7a86e).into(),
                type_name: rgb(0x88b4c4).into(),
                macro_or_attr: rgb(0xc49bbb).into(),
            }
        } else {
            // Light theme palette
            Self {
                keyword: rgb(0x9e3f16).into(),
                string: rgb(0x3a6b2e).into(),
                comment: rgb(0x6e736a).into(),
                number: rgb(0x8a5a14).into(),
                type_name: rgb(0x285e75).into(),
                macro_or_attr: rgb(0x733b6a).into(),
            }
        }
    }
}

impl CodeHighlighter for BasicCodeHighlighter {
    fn highlight_line(&self, lang: &str, line: &str) -> Vec<CodeHighlightSpan> {
        tokenize_code_line(lang, line)
            .into_iter()
            .map(|tok| {
                let (color, bold, italic) = match tok.kind {
                    CodeTokenKind::Keyword => (self.keyword, true, false),
                    CodeTokenKind::String => (self.string, false, false),
                    CodeTokenKind::Comment => (self.comment, false, true),
                    CodeTokenKind::Number => (self.number, false, false),
                    CodeTokenKind::TypeName => (self.type_name, false, false),
                    CodeTokenKind::MacroOrAttr => (self.macro_or_attr, false, false),
                };
                CodeHighlightSpan {
                    range: tok.range,
                    color,
                    bold,
                    italic,
                }
            })
            .collect()
    }
}
