//! `tuff-live` — standalone Obsidian-style live-preview Markdown editor for GPUI.
//!
//! Designed with zero dependency on `mdpad-core` so other GPUI applications can
//! reuse the pure-Rust syntax/projection engine and the `LiveEditor` widget directly.

pub mod buffer;
pub mod element;
pub mod highlight;
pub mod projection;
pub mod state;
pub mod syntax;
pub mod theme;
pub mod widget;

pub use buffer::TextBuffer;
pub use element::LiveEditor;
pub use highlight::{BasicCodeHighlighter, CodeHighlightSpan, CodeHighlighter};
pub use projection::{
    project_line, AtomKind, Bias, CalloutEdge, CodeBlockEdge, LineProjection, LinkTarget,
    MapSegment, ProjectionContext, RevealPolicy, SpanStyle, StyledSpan,
};
pub use state::{LineGeometryCache, LiveEditorState, PaintedLineGeometry, ScrollAlign};
pub use syntax::{
    parse_table_cells, scan_inlines, CalloutKind, DocumentSyntax, InlineSpan, LineKind, LineSyntax,
    TableAlign,
};
pub use theme::LiveTheme;
pub use widget::{BlockWidgetContext, BlockWidgetProvider, LiveEvent};
