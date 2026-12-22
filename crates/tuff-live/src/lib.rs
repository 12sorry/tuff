//! `tuff-live` — standalone Obsidian-style live-preview Markdown editor for GPUI.
//!
//! Built on top of the zero-dependency pure-Rust [`tuff_live_core`] engine and
//! re-exports all core modules and types so GPUI hosts only need a single dependency.

pub mod element;
pub mod highlight;
pub mod state;
pub mod theme;
pub mod widget;

pub use tuff_live_core::{buffer, editing, history, projection, syntax};

pub use element::LiveEditor;
pub use highlight::{
    tokenize_code_line, BasicCodeHighlighter, CodeHighlightSpan, CodeHighlighter, CodeToken,
    CodeTokenKind,
};
pub use state::{LineGeometryCache, LiveEditorState, PaintedLineGeometry, ScrollAlign};
pub use theme::LiveTheme;
pub use tuff_live_core::{
    is_list_line, outdent_remove_len, parse_table_cells, project_line, scan_inlines,
    smart_newline_edit, toggle_checkbox_edit, AtomKind, Bias, CalloutEdge, CalloutKind,
    CodeBlockEdge, DocumentSyntax, EditHistory, HistorySnapshot, InlineSpan, LineKind,
    LineProjection, LineSyntax, LinkTarget, MapSegment, ProjectionContext, RevealPolicy, SpanStyle,
    StyledSpan, TableAlign, TextBuffer,
};
pub use widget::{BlockWidgetContext, BlockWidgetProvider, LiveEvent};
