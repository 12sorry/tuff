//! `tuff-live-core` — UI-agnostic pure-Rust Obsidian-style live-preview Markdown engine.
//!
//! Zero external dependencies so any Rust UI backend (GPUI, CPUI, iced, ratatui, etc.)
//! can reuse the canonical UTF-8 buffer, line/inline syntax scanner, bidirectional
//! projection engine (`doc_byte <-> visual_byte`), code tokenizer, editing helpers, and
//! undo/redo history directly.

pub mod buffer;
pub mod editing;
pub mod highlight;
pub mod history;
pub mod projection;
pub mod syntax;

pub use buffer::TextBuffer;
pub use editing::{is_list_line, outdent_remove_len, smart_newline_edit, toggle_checkbox_edit};
pub use highlight::{tokenize_code_line, CodeToken, CodeTokenKind};
pub use history::{EditHistory, HistorySnapshot};
pub use projection::{
    project_line, AtomKind, Bias, CalloutEdge, CodeBlockEdge, LineProjection, LinkTarget,
    MapSegment, ProjectionContext, RevealPolicy, SpanStyle, StyledSpan,
};
pub use syntax::{
    parse_table_cells, scan_inlines, CalloutKind, DocumentSyntax, InlineSpan, LineKind, LineSyntax,
    TableAlign,
};
