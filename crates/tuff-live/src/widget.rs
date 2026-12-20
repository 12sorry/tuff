//! Extension points for custom block widgets (images, math, diagrams, etc.).

use std::ops::Range;

use gpui_kit::{AnyElement, App, Window};

use crate::syntax::LineSyntax;

/// Events emitted by [`crate::LiveEditorState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveEvent {
    /// Document text was edited.
    Change,
    /// Selection or caret position changed.
    CursorMoved,
    /// A task checkbox was clicked and mutated in the buffer.
    CheckboxToggled { offset: usize, checked: bool },
    /// A link or wikilink was clicked (with modifier or in readonly mode).
    LinkClicked { url: String, is_wikilink: bool },
}

/// Metadata passed to [`BlockWidgetProvider::render_block`] for a logical line.
pub struct BlockWidgetContext<'a> {
    pub line_index: usize,
    pub doc_range: Range<usize>,
    pub source: &'a str,
    pub line_syntax: &'a LineSyntax,
    /// True when the cursor/selection touches this line or its multi-line block.
    pub active: bool,
    /// For fenced code blocks, the opening fence language tag (first token).
    pub block_lang: Option<&'a str>,
    /// For closed multi-line code/math blocks or single-line math, the inner body slice.
    pub block_body: Option<&'a str>,
    /// Available content column width in logical pixels.
    pub max_width: f32,
}

/// Optional host-supplied renderer for rich block widgets placed inside the
/// editor's virtual list (images, WASM math, diagrams, custom code blocks).
pub trait BlockWidgetProvider: Send + Sync {
    /// Whether this provider renders inline/standalone image embeds.
    fn handles_images(&self) -> bool {
        false
    }

    /// Whether this provider renders display math blocks (`$$...$$`).
    fn handles_math(&self) -> bool {
        false
    }

    /// Whether this provider renders fenced code blocks for `lang`.
    fn handles_code_fence(&self, _lang: &str) -> bool {
        false
    }

    /// Monotonic revision bumped when async widget renders finish so the
    /// editor remeasures cached list row heights.
    fn widget_revision(&self) -> u64 {
        0
    }

    /// Return an extra widget element to render for `ctx.line_index` or `None`
    /// when no widget applies.
    fn render_block(
        &self,
        ctx: BlockWidgetContext<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement>;
}
