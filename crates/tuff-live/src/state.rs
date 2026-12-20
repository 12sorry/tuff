//! Interactive state entity for `LiveEditor` including IME (`EntityInputHandler`),
//! selection, drag-freeze, read-until-focus, and line geometry caching.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{
    point, px, size, Bounds, ClipboardItem, Context, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, Point, UTF16Selection,
    Window, WrappedLineLayout,
};

/// Vertical alignment used when programmatically scrolling a line into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAlign {
    Top,
    Center,
    Bottom,
}

use crate::buffer::TextBuffer;
use crate::highlight::{BasicCodeHighlighter, CodeHighlighter};
use crate::projection::{project_line, Bias, LineProjection, ProjectionContext, RevealPolicy};
use crate::syntax::{DocumentSyntax, LineKind};
use crate::theme::LiveTheme;
use crate::widget::{BlockWidgetProvider, LiveEvent};

const HISTORY_LIMIT: usize = 200;
const HISTORY_GROUP_WINDOW: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct HistorySnapshot {
    text: String,
    selection: Range<usize>,
    reversed: bool,
}

/// Cached shaping/layout geometry for a painted logical line.
#[derive(Clone)]
pub struct PaintedLineGeometry {
    pub bounds: Bounds<Pixels>,
    pub text_origin: Point<Pixels>,
    pub line_height: Pixels,
    pub wrapped: Arc<WrappedLineLayout>,
    pub projection: Arc<LineProjection>,
    /// Clickable checkbox bounds (screen space) and document byte offset of `[`.
    pub checkbox_hit: Option<(Bounds<Pixels>, usize)>,
}

/// Shared per-frame geometry cache written during `prepaint` and read by hit-testing & IME.
pub type LineGeometryCache = Rc<RefCell<HashMap<usize, PaintedLineGeometry>>>;

/// State entity powering [`crate::LiveEditor`].
pub struct LiveEditorState {
    buffer: TextBuffer,
    syntax: DocumentSyntax,
    list_state: ListState,
    focus_handle: FocusHandle,
    theme: LiveTheme,
    reveal_policy: RevealPolicy,
    selection: Range<usize>,
    selection_reversed: bool,
    extra_selections: Vec<Range<usize>>,
    goal_x: Option<Pixels>,
    marked_range: Option<Range<usize>>,
    /// Read-until-focus: stays `false` until the editor receives focus once.
    has_been_focused: bool,
    /// Mouse-drag freeze: while dragging, reveal uses `frozen_selection`.
    dragging: bool,
    frozen_selection: Option<Range<usize>>,
    readonly: bool,
    search_matches: Vec<Range<usize>>,
    search_current: Option<usize>,
    hovered_link: Option<(String, bool, Point<Pixels>)>,
    widget_provider: Option<Arc<dyn BlockWidgetProvider>>,
    last_widget_revision: u64,
    code_highlighter: Option<Arc<dyn CodeHighlighter>>,
    custom_highlighter: bool,
    builtin_history: bool,
    smart_lists: bool,
    undo_stack: Vec<HistorySnapshot>,
    redo_stack: Vec<HistorySnapshot>,
    last_history_at: Option<Instant>,
    geometry: LineGeometryCache,
    /// Last document-level bounds painted by the root editor element.
    pub(crate) last_bounds: Bounds<Pixels>,
    /// Last content column width override passed to `LiveEditor`.
    pub(crate) last_content_width: Option<f32>,
    /// Cached projection generation incremented on edits/config changes.
    revision: u64,
    projection_cache: RefCell<(u64, HashMap<usize, Arc<LineProjection>>)>,
}

impl Focusable for LiveEditorState {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<LiveEvent> for LiveEditorState {}

impl LiveEditorState {
    /// Construct a new live-preview editor state initialized with `initial_text`.
    pub fn new(initial_text: impl Into<String>, cx: &mut Context<Self>) -> Self {
        let buffer = TextBuffer::new(initial_text);
        let syntax = DocumentSyntax::parse(&buffer);
        let list_state = ListState::new(buffer.line_count(), ListAlignment::Top, px(240.));
        let theme = LiveTheme::default();
        let code_highlighter: Option<Arc<dyn CodeHighlighter>> =
            Some(Arc::new(BasicCodeHighlighter::from_theme(&theme)));
        Self {
            buffer,
            syntax,
            list_state,
            focus_handle: cx.focus_handle(),
            theme,
            reveal_policy: RevealPolicy::PerSpan,
            selection: 0..0,
            selection_reversed: false,
            extra_selections: Vec::new(),
            goal_x: None,
            marked_range: None,
            has_been_focused: false,
            dragging: false,
            frozen_selection: None,
            readonly: false,
            search_matches: Vec::new(),
            search_current: None,
            hovered_link: None,
            widget_provider: None,
            last_widget_revision: 0,
            code_highlighter,
            custom_highlighter: false,
            builtin_history: true,
            smart_lists: true,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_history_at: None,
            geometry: Rc::new(RefCell::new(HashMap::new())),
            last_bounds: Bounds::default(),
            last_content_width: None,
            revision: 0,
            projection_cache: RefCell::new((0, HashMap::new())),
        }
    }

    /// Borrow the raw UTF-8 document text.
    pub fn value(&self) -> &str {
        self.buffer.as_str()
    }

    /// Borrow the underlying [`TextBuffer`].
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Borrow the parsed [`DocumentSyntax`].
    pub fn syntax(&self) -> &DocumentSyntax {
        &self.syntax
    }

    /// Clone the [`ListState`] driving the virtualized line list.
    pub fn list_state(&self) -> ListState {
        self.list_state.clone()
    }

    /// Clone the shared per-frame geometry cache.
    pub fn geometry_cache(&self) -> LineGeometryCache {
        self.geometry.clone()
    }

    /// Active theme.
    pub fn theme(&self) -> &LiveTheme {
        &self.theme
    }

    /// Update the active theme and remeasure visible lines.
    pub fn set_theme(&mut self, theme: LiveTheme, cx: &mut Context<Self>) {
        self.theme = theme;
        if !self.custom_highlighter {
            self.code_highlighter = Some(Arc::new(BasicCodeHighlighter::from_theme(&self.theme)));
        }
        self.bump_revision();
        self.list_state.remeasure();
        cx.notify();
    }

    /// Enable or disable the built-in Undo/Redo stack (`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`).
    ///
    /// Hosts with their own unified history (like `mdpad` with Vim) should pass `false`.
    pub fn set_builtin_history(&mut self, enabled: bool) {
        self.builtin_history = enabled;
        if !enabled {
            self.clear_history();
        }
    }

    /// Enable or disable smart list/checkbox continuation on `Enter` and `Tab` indenting.
    pub fn set_smart_lists(&mut self, enabled: bool) {
        self.smart_lists = enabled;
    }

    /// Clear built-in Undo/Redo history.
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_history_at = None;
    }

    /// Install a custom syntax highlighter for fenced code blocks (or `None` to disable).
    pub fn set_code_highlighter(
        &mut self,
        highlighter: Option<Arc<dyn CodeHighlighter>>,
        cx: &mut Context<Self>,
    ) {
        self.custom_highlighter = true;
        self.code_highlighter = highlighter;
        self.bump_revision();
        self.list_state.remeasure();
        cx.notify();
    }

    /// Borrow the active code highlighter, if any.
    pub fn code_highlighter(&self) -> Option<&Arc<dyn CodeHighlighter>> {
        self.code_highlighter.as_ref()
    }

    /// Return the first info-string language token for a fenced `CodeLine`.
    pub fn code_line_language(&self, line_ix: usize) -> Option<String> {
        let syn = self.syntax.lines.get(line_ix)?;
        let LineKind::CodeLine { block_lines } = &syn.kind else {
            return None;
        };
        let open = self.syntax.lines.get(block_lines.start)?;
        let LineKind::CodeFence {
            info: Some(range), ..
        } = &open.kind
        else {
            return None;
        };
        self.buffer
            .slice(range.clone())
            .split_whitespace()
            .next()
            .map(str::to_owned)
    }

    /// Undo the last edit using the built-in history stack.
    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        if self.readonly || !self.builtin_history {
            return false;
        }
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.snapshot());
        if self.redo_stack.len() > HISTORY_LIMIT {
            self.redo_stack.remove(0);
        }
        self.restore_snapshot(prev, cx);
        true
    }

    /// Redo the last undone edit using the built-in history stack.
    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        if self.readonly || !self.builtin_history {
            return false;
        }
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.snapshot());
        if self.undo_stack.len() > HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.restore_snapshot(next, cx);
        true
    }

    fn snapshot(&self) -> HistorySnapshot {
        HistorySnapshot {
            text: self.buffer.as_str().to_owned(),
            selection: self.selection.clone(),
            reversed: self.selection_reversed,
        }
    }

    fn record_history(&mut self, force: bool) {
        if !self.builtin_history {
            return;
        }
        let now = Instant::now();
        let should_push = force
            || self.undo_stack.is_empty()
            || self
                .last_history_at
                .is_none_or(|at| now.duration_since(at) > HISTORY_GROUP_WINDOW);
        if should_push {
            self.undo_stack.push(self.snapshot());
            if self.undo_stack.len() > HISTORY_LIMIT {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
        self.last_history_at = if force { None } else { Some(now) };
    }

    fn restore_snapshot(&mut self, snap: HistorySnapshot, cx: &mut Context<Self>) {
        self.buffer.set_text(snap.text);
        self.syntax = DocumentSyntax::parse(&self.buffer);
        self.selection = self.buffer.clamp_range(snap.selection);
        self.selection_reversed = snap.reversed;
        self.extra_selections.clear();
        self.marked_range = None;
        self.goal_x = None;
        self.last_history_at = None;
        self.geometry.borrow_mut().clear();
        self.list_state.reset(self.buffer.line_count());
        self.bump_revision();
        self.list_state
            .scroll_to_reveal_item(self.buffer.byte_to_line(self.cursor()));
        cx.emit(LiveEvent::Change);
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    /// Active reveal policy.
    pub fn reveal_policy(&self) -> RevealPolicy {
        self.reveal_policy
    }

    /// Switch reveal policy (`PerSpan` / `PerLine` / `AlwaysRaw`).
    pub fn set_reveal_policy(&mut self, policy: RevealPolicy, cx: &mut Context<Self>) {
        if self.reveal_policy != policy {
            self.reveal_policy = policy;
            self.bump_revision();
            self.list_state.remeasure();
            cx.notify();
        }
    }

    /// Whether the editor has ever been focused (`read-until-focus` latch).
    pub fn has_been_focused(&self) -> bool {
        self.has_been_focused
    }

    /// Mark the editor as focused (latches `has_been_focused = true`).
    pub fn mark_focused(&mut self, cx: &mut Context<Self>) {
        if !self.has_been_focused {
            self.has_been_focused = true;
            self.bump_revision();
            self.list_state.remeasure();
            cx.notify();
        }
    }

    /// Whether a mouse drag selection is currently active (reveal frozen).
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Whether IME composition (`marked_range`) is active.
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// Attach or remove an optional [`BlockWidgetProvider`].
    pub fn set_widget_provider(
        &mut self,
        provider: Option<Arc<dyn BlockWidgetProvider>>,
        cx: &mut Context<Self>,
    ) {
        self.last_widget_revision = provider.as_ref().map_or(0, |p| p.widget_revision());
        self.widget_provider = provider;
        self.bump_revision();
        self.list_state.remeasure();
        cx.notify();
    }

    /// Re-measure list rows if the host widget provider completed async renders.
    pub(crate) fn sync_widget_revision(&mut self) {
        let rev = self
            .widget_provider
            .as_ref()
            .map_or(0, |p| p.widget_revision());
        if rev != self.last_widget_revision {
            self.last_widget_revision = rev;
            self.bump_revision();
            self.list_state.remeasure();
        }
    }

    /// Currently hovered link target when Ctrl/Cmd is held.
    pub fn hovered_link(&self) -> Option<(&str, bool, Point<Pixels>)> {
        self.hovered_link
            .as_ref()
            .map(|(url, is_wiki, pos)| (url.as_str(), *is_wiki, *pos))
    }

    /// Update link hover state for Ctrl/Cmd-hover pointer cursor and URL tooltip.
    pub fn update_hover(&mut self, pos: Point<Pixels>, ctrl_or_cmd: bool, cx: &mut Context<Self>) {
        let next = if ctrl_or_cmd {
            self.link_at_point(pos)
                .map(|(url, is_wiki)| (url, is_wiki, pos))
        } else {
            None
        };
        let changed = match (&self.hovered_link, &next) {
            (None, None) => false,
            (Some((u1, w1, _)), Some((u2, w2, _))) => u1 != u2 || w1 != w2,
            _ => true,
        };
        if changed {
            self.hovered_link = next;
            cx.notify();
        }
    }

    /// Extract `(block_lang, block_body)` for fenced code/math/svg blocks or single-line math.
    pub fn block_body_and_lang(&self, line_ix: usize) -> (Option<&str>, Option<&str>) {
        let Some(line) = self.syntax.lines.get(line_ix) else {
            return (None, None);
        };
        match &line.kind {
            crate::syntax::LineKind::CodeFence {
                block_lines,
                closed,
                ..
            } => {
                let lang =
                    self.syntax
                        .lines
                        .get(block_lines.start)
                        .and_then(|open| match &open.kind {
                            crate::syntax::LineKind::CodeFence {
                                info: Some(range), ..
                            } => self.buffer.slice(range.clone()).split_whitespace().next(),
                            _ => None,
                        });
                let body = if *closed && block_lines.len() >= 2 {
                    let body_start = self
                        .syntax
                        .lines
                        .get(block_lines.start + 1)
                        .map(|l| l.doc_range.start)
                        .unwrap_or(0);
                    let body_end = self
                        .syntax
                        .lines
                        .get(block_lines.end - 1)
                        .map(|l| l.doc_range.start)
                        .unwrap_or(body_start);
                    if body_end > body_start {
                        Some(self.buffer.slice(body_start..body_end))
                    } else {
                        Some("")
                    }
                } else {
                    None
                };
                (lang, body)
            }
            crate::syntax::LineKind::MathFence {
                block_lines,
                closed,
                ..
            } => {
                let body = if *closed && block_lines.len() >= 2 {
                    let body_start = self
                        .syntax
                        .lines
                        .get(block_lines.start + 1)
                        .map(|l| l.doc_range.start)
                        .unwrap_or(0);
                    let body_end = self
                        .syntax
                        .lines
                        .get(block_lines.end - 1)
                        .map(|l| l.doc_range.start)
                        .unwrap_or(body_start);
                    if body_end > body_start {
                        Some(self.buffer.slice(body_start..body_end))
                    } else {
                        Some("")
                    }
                } else {
                    None
                };
                (None, body)
            }
            crate::syntax::LineKind::MathSingleLine { content } => {
                (None, Some(self.buffer.slice(content.clone())))
            }
            crate::syntax::LineKind::HtmlSvg {
                block_lines,
                closed,
            } => {
                let body = if *closed && !block_lines.is_empty() {
                    self.syntax
                        .lines
                        .get(block_lines.start)
                        .zip(self.syntax.lines.get(block_lines.end - 1))
                        .map(|(first, last)| {
                            self.buffer.slice(first.doc_range.start..last.doc_range.end)
                        })
                } else {
                    None
                };
                (Some("svg"), body)
            }
            _ => (None, None),
        }
    }

    /// True if the selection touches `line_ix` or its enclosing multi-line code/math block.
    pub fn is_line_or_block_active(&self, line_ix: usize) -> bool {
        if !self.has_been_focused {
            return false;
        }
        let Some(line) = self.syntax.lines.get(line_ix) else {
            return false;
        };
        let sel = self.effective_selection();
        match &line.kind {
            crate::syntax::LineKind::CodeFence { block_lines, .. }
            | crate::syntax::LineKind::CodeLine { block_lines }
            | crate::syntax::LineKind::MathFence { block_lines, .. }
            | crate::syntax::LineKind::MathLine { block_lines }
            | crate::syntax::LineKind::TableRow { block_lines, .. }
            | crate::syntax::LineKind::CalloutHeader { block_lines, .. }
            | crate::syntax::LineKind::CalloutBody { block_lines, .. }
            | crate::syntax::LineKind::HtmlSvg { block_lines, .. } => {
                crate::projection::block_intersects_selection(&self.syntax, block_lines, sel)
            }
            _ => crate::projection::line_intersects_selection(&line.doc_range, sel),
        }
    }

    /// Focus the editor and move the cursor onto `byte_offset` (unfolding any collapsed block).
    pub fn focus_offset(
        &mut self,
        byte_offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.has_been_focused = true;
        let clamped = self.buffer.clamp_char_boundary(byte_offset);
        let line_ix = self.buffer.byte_to_line(clamped);
        let old_lines = self.selection_line_range(&self.selection);
        self.selection = clamped..clamped;
        self.selection_reversed = false;
        self.extra_selections.clear();
        self.goal_x = None;
        let new_lines = self.selection_line_range(&self.selection);
        self.bump_revision();
        self.remeasure_line_union(old_lines, new_lines);
        self.list_state.scroll_to_reveal_item(line_ix);
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    /// Focus the editor and move the cursor onto `line_ix` (unfolding any collapsed widget).
    pub fn focus_line(&mut self, line_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let line_ix = line_ix.min(self.buffer.line_count().saturating_sub(1));
        let start = self.buffer.line_range(line_ix).start;
        self.focus_offset(start, window, cx);
    }

    /// Borrow the active widget provider, if any.
    pub fn widget_provider(&self) -> Option<&Arc<dyn BlockWidgetProvider>> {
        self.widget_provider.as_ref()
    }

    /// Replace the entire document text, clamping selection and resetting the list.
    pub fn set_value(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        self.syntax = DocumentSyntax::parse(&self.buffer);
        self.selection = self.buffer.clamp_range(self.selection.clone());
        self.extra_selections.clear();
        self.marked_range = None;
        self.hovered_link = None;
        self.clear_history();
        self.geometry.borrow_mut().clear();
        self.list_state.reset(self.buffer.line_count());
        self.bump_revision();
        cx.notify();
    }

    /// Replace a UTF-8 byte range in the buffer and place the caret after the insertion.
    ///
    /// Note: this programmatic mutation succeeds even in `readonly` mode so host modal
    /// editors (e.g. Vim Normal/Visual/Replace) can apply edits while interactive user
    /// typing and IME remain blocked by `readonly`.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let old_lines = self.buffer.line_count();
        let inserted = self.buffer.replace_range(range, text);
        self.syntax = DocumentSyntax::parse(&self.buffer);
        self.selection = inserted.end..inserted.end;
        self.selection_reversed = false;
        self.extra_selections.clear();
        self.goal_x = None;
        self.sync_list_after_edit(old_lines);
        self.bump_revision();
        cx.emit(LiveEvent::Change);
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    /// Active canonical document selection range (`start <= end`, UTF-8 bytes).
    pub fn selected_range(&self) -> Range<usize> {
        self.selection.clone()
    }

    /// Text currently covered by the primary selection.
    pub fn selected_text(&self) -> &str {
        self.buffer.slice(self.selection.clone())
    }

    /// Additional non-primary selection ranges (used for block/multi-cursor selections).
    pub fn extra_selections(&self) -> &[Range<usize>] {
        &self.extra_selections
    }

    /// Set the canonical document selection range.
    pub fn set_selected_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.set_selected_range_with_direction(range, false, cx);
    }

    /// Set the canonical document selection range and direction (`reversed = true` places the
    /// active head at `range.start`).
    pub fn set_selected_range_with_direction(
        &mut self,
        range: Range<usize>,
        reversed: bool,
        cx: &mut Context<Self>,
    ) {
        let clamped = self.buffer.clamp_range(range);
        let had_extras = !self.extra_selections.is_empty();
        if had_extras {
            self.extra_selections.clear();
        }
        let changed =
            clamped != self.selection || self.selection_reversed != reversed || had_extras;
        if changed {
            let old_lines = self.selection_line_range(&self.selection);
            self.selection = clamped;
            self.selection_reversed = reversed;
            self.goal_x = None;
            let new_lines = self.selection_line_range(&self.selection);
            if !self.dragging {
                self.bump_revision();
                if had_extras {
                    self.list_state.remeasure();
                } else {
                    self.remeasure_line_union(old_lines, new_lines);
                }
                self.list_state
                    .scroll_to_reveal_item(self.buffer.byte_to_line(self.cursor()));
            }
            cx.emit(LiveEvent::CursorMoved);
            cx.notify();
        }
    }

    /// Set a primary selection together with additional non-primary selections (e.g. Vim block visual).
    pub fn set_selections(
        &mut self,
        primary: Range<usize>,
        extras: Vec<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let clamped_primary = self.buffer.clamp_range(primary);
        let clamped_extras = extras
            .into_iter()
            .map(|r| self.buffer.clamp_range(r))
            .collect();
        self.selection = clamped_primary;
        self.selection_reversed = false;
        self.extra_selections = clamped_extras;
        self.goal_x = None;
        self.bump_revision();
        self.list_state.remeasure();
        self.list_state
            .scroll_to_reveal_item(self.buffer.byte_to_line(self.cursor()));
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    /// Toggle block-caret rendering (typically tied to Vim non-Insert modes).
    pub fn set_block_cursor(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.theme.block_cursor != enabled {
            self.theme.block_cursor = enabled;
            cx.notify();
        }
    }

    /// Range of logical line indices painted during the last frame.
    pub fn visible_line_range(&self) -> Option<Range<usize>> {
        let geom = self.geometry.borrow();
        let mut iter = geom.keys().copied();
        let first = iter.next()?;
        let (mut min, mut max) = (first, first);
        for ix in iter {
            if ix < min {
                min = ix;
            }
            if ix > max {
                max = ix;
            }
        }
        Some(min..(max + 1))
    }

    /// Scroll so `line_ix` sits at the top, center, or bottom of the viewport.
    pub fn scroll_to_line_align(
        &mut self,
        line_ix: usize,
        align: ScrollAlign,
        cx: &mut Context<Self>,
    ) {
        let count = self.buffer.line_count();
        if count == 0 {
            return;
        }
        let last = count - 1;
        let target = match align {
            ScrollAlign::Top => line_ix.min(last),
            ScrollAlign::Center => {
                let half = self.visible_line_range().map(|r| r.len() / 2).unwrap_or(10);
                line_ix.saturating_sub(half).min(last)
            }
            ScrollAlign::Bottom => {
                let vis = self
                    .visible_line_range()
                    .map(|r| r.len().saturating_sub(1))
                    .unwrap_or(20);
                line_ix.saturating_sub(vis).min(last)
            }
        };
        self.list_state.scroll_to(ListOffset {
            item_ix: target,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// True if the active selection head is at `selection.start` rather than `selection.end`.
    pub fn is_selection_reversed(&self) -> bool {
        self.selection_reversed
    }

    /// Active caret byte offset (the head of the selection).
    pub fn cursor(&self) -> usize {
        if self.selection_reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// Toggle readonly mode.
    pub fn set_readonly(&mut self, readonly: bool) {
        self.readonly = readonly;
    }

    /// Move keyboard focus to this editor.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.mark_focused(cx);
    }

    /// Update search match highlights (triggers search-aware reveal of hidden syntax).
    pub fn set_search_highlights(
        &mut self,
        matches: Vec<Range<usize>>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.search_matches = matches;
        self.search_current = current;
        self.bump_revision();
        self.list_state.remeasure();
        cx.notify();
    }

    /// Search matches slice.
    pub fn search_matches(&self) -> &[Range<usize>] {
        &self.search_matches
    }

    /// Current highlighted search match index.
    pub fn search_current(&self) -> Option<usize> {
        self.search_current
    }

    /// Toggle a task list checkbox at the byte offset of `[` **without** moving
    /// the caret or scrolling (mirrors Obsidian / ZenNotes behavior).
    pub fn toggle_checkbox_at(&mut self, bracket_offset: usize, cx: &mut Context<Self>) -> bool {
        if self.readonly {
            return false;
        }
        let bytes = self.buffer.as_str().as_bytes();
        if bracket_offset + 2 >= bytes.len()
            || bytes[bracket_offset] != b'['
            || bytes[bracket_offset + 2] != b']'
        {
            return false;
        }
        let check_pos = bracket_offset + 1;
        let (replacement, checked) = match bytes[check_pos] {
            b' ' => ("x", true),
            b'x' | b'X' => (" ", false),
            _ => return false,
        };
        let saved_sel = self.selection.clone();
        let saved_rev = self.selection_reversed;
        let saved_goal = self.goal_x;
        self.record_history(true);

        self.buffer
            .replace_range(check_pos..(check_pos + 1), replacement);
        self.syntax = DocumentSyntax::parse(&self.buffer);
        self.selection = self.buffer.clamp_range(saved_sel);
        self.selection_reversed = saved_rev;
        self.goal_x = saved_goal;
        let line_ix = self.buffer.byte_to_line(bracket_offset);
        self.bump_revision();
        self.list_state.remeasure_items(line_ix..(line_ix + 1));
        cx.emit(LiveEvent::CheckboxToggled {
            offset: bracket_offset,
            checked,
        });
        cx.emit(LiveEvent::Change);
        cx.notify();
        true
    }

    /// Effective selection used for syntax reveal (frozen during mouse drag).
    pub fn effective_selection(&self) -> &Range<usize> {
        if self.dragging {
            self.frozen_selection.as_ref().unwrap_or(&self.selection)
        } else {
            &self.selection
        }
    }

    /// Return the cached [`LineProjection`] for `line_ix`, building it on demand.
    pub fn projection_for_line(&self, line_ix: usize) -> Arc<LineProjection> {
        let mut cache = self.projection_cache.borrow_mut();
        if cache.0 != self.revision {
            cache.0 = self.revision;
            cache.1.clear();
        }
        if let Some(existing) = cache.1.get(&line_ix) {
            return existing.clone();
        }
        let (has_image_widget, has_math_widget, code_fence_is_widget) =
            if let Some(provider) = self.widget_provider.as_ref() {
                let code_widget = match self.syntax.lines.get(line_ix).map(|l| &l.kind) {
                    Some(crate::syntax::LineKind::CodeFence { block_lines, .. })
                    | Some(crate::syntax::LineKind::CodeLine { block_lines }) => self
                        .syntax
                        .lines
                        .get(block_lines.start)
                        .and_then(|open| match &open.kind {
                            crate::syntax::LineKind::CodeFence {
                                info: Some(range), ..
                            } => self.buffer.slice(range.clone()).split_whitespace().next(),
                            _ => None,
                        })
                        .is_some_and(|lang| provider.handles_code_fence(lang)),
                    _ => false,
                };
                (
                    provider.handles_images(),
                    provider.handles_math(),
                    code_widget,
                )
            } else {
                (false, false, false)
            };
        let ctx = ProjectionContext {
            selection: self.effective_selection(),
            focused_ever: self.has_been_focused,
            composing: self.marked_range.is_some(),
            search_matches: &self.search_matches,
            policy: self.reveal_policy,
            heading_marks: self.theme.heading_marks,
            mono_task_markers: self.theme.mono_task_markers,
            has_image_widget,
            has_math_widget,
            code_fence_is_widget,
            callout_labels: Some(self.theme.callout_labels),
        };
        let proj = Arc::new(project_line(&self.buffer, &self.syntax, line_ix, &ctx));
        cache.1.insert(line_ix, proj.clone());
        proj
    }

    /// Hit-test a window point to a link or wikilink target (`(url, is_wikilink)`).
    pub fn link_at_point(&self, pos: Point<Pixels>) -> Option<(String, bool)> {
        let geom = self.geometry.borrow();
        for g in geom.values() {
            if g.projection.hide_entire_line || !g.bounds.contains(&pos) {
                continue;
            }
            let local = point(
                (pos.x - g.text_origin.x).max(px(0.)),
                (pos.y - g.text_origin.y).max(px(0.)),
            );
            let vis_byte = match g.wrapped.closest_index_for_position(local, g.line_height) {
                Ok(ix) | Err(ix) => ix,
            };
            for target in &g.projection.link_targets {
                if vis_byte >= target.visual.start && vis_byte <= target.visual.end {
                    return Some((target.url.clone(), target.is_wikilink));
                }
            }
        }
        None
    }

    /// Begin a mouse interaction at `pos` (handles checkbox clicks and drag freeze).
    pub fn mouse_down(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse_down_with_open_link(pos, shift, false, window, cx);
    }

    /// Like [`Self::mouse_down`], optionally opening a link/wikilink when `open_link` is true
    /// (typically Ctrl/Cmd+Click).
    pub fn mouse_down_with_open_link(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        open_link: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse_down_click(pos, shift, open_link, 1, window, cx);
    }

    /// Full mouse-down handler supporting link opening and double/triple-click selection.
    pub fn mouse_down_click(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        open_link: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.hovered_link = None;
        let was_focused = self.has_been_focused;
        self.has_been_focused = true;

        if open_link {
            if let Some((url, is_wikilink)) = self.link_at_point(pos) {
                cx.emit(LiveEvent::LinkClicked { url, is_wikilink });
                return;
            }
        }

        // First check if the user clicked an interactive task checkbox.
        let checkbox_hit = {
            let geom = self.geometry.borrow();
            geom.values().find_map(|g| {
                g.checkbox_hit.and_then(|(cb_bounds, offset)| {
                    if cb_bounds.contains(&pos) {
                        Some(offset)
                    } else {
                        None
                    }
                })
            })
        };
        if let Some(offset) = checkbox_hit {
            self.toggle_checkbox_at(offset, cx);
            return;
        }

        if click_count == 2 {
            if let Some(byte) = self.doc_offset_for_point(pos) {
                let word = self.buffer.word_range_at(byte);
                let old_lines = self.selection_line_range(&self.selection);
                self.extra_selections.clear();
                self.dragging = false;
                self.frozen_selection = None;
                self.selection = word;
                self.selection_reversed = false;
                self.goal_x = None;
                let new_lines = self.selection_line_range(&self.selection);
                self.bump_revision();
                self.remeasure_line_union(old_lines, new_lines);
                cx.emit(LiveEvent::CursorMoved);
                cx.notify();
                return;
            }
        } else if click_count >= 3 {
            if let Some(byte) = self.doc_offset_for_point(pos) {
                let line_ix = self.buffer.byte_to_line(byte);
                let line_range = self.buffer.line_range(line_ix);
                let old_lines = self.selection_line_range(&self.selection);
                self.extra_selections.clear();
                self.dragging = false;
                self.frozen_selection = None;
                self.selection = line_range;
                self.selection_reversed = false;
                self.goal_x = None;
                let new_lines = self.selection_line_range(&self.selection);
                self.bump_revision();
                self.remeasure_line_union(old_lines, new_lines);
                cx.emit(LiveEvent::CursorMoved);
                cx.notify();
                return;
            }
        }

        // Freeze reveal projection before updating selection so text never shifts under cursor.
        self.extra_selections.clear();
        self.frozen_selection = Some(self.selection.clone());
        self.dragging = true;

        if let Some(byte) = self.doc_offset_for_point(pos) {
            self.set_cursor_with_shift(byte, shift, false);
            if !was_focused {
                self.bump_revision();
            }
            cx.emit(LiveEvent::CursorMoved);
            cx.notify();
        } else if !was_focused {
            self.bump_revision();
            cx.notify();
        }
    }

    /// Extend selection during mouse drag (projection remains frozen).
    pub fn mouse_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if let Some(byte) = self.doc_offset_for_point(pos) {
            self.set_cursor_with_shift(byte, true, false);
            cx.emit(LiveEvent::CursorMoved);
            cx.notify();
        }
    }

    /// End mouse drag and unfreeze reveal projection.
    pub fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        self.frozen_selection = None;
        self.bump_revision();
        self.list_state.remeasure();
        cx.notify();
    }

    /// Hit-test a window point to a canonical document UTF-8 byte offset.
    pub fn doc_offset_for_point(&self, pos: Point<Pixels>) -> Option<usize> {
        let geom = self.geometry.borrow();
        let mut best: Option<&PaintedLineGeometry> = None;
        let mut best_dist = f32::INFINITY;

        for g in geom.values() {
            if g.projection.hide_entire_line {
                continue;
            }
            if pos.y >= g.bounds.top() && pos.y <= g.bounds.bottom() {
                best = Some(g);
                break;
            }
            let dist = if pos.y < g.bounds.top() {
                (g.bounds.top() - pos.y).as_f32()
            } else {
                (pos.y - g.bounds.bottom()).as_f32()
            };
            if dist < best_dist {
                best_dist = dist;
                best = Some(g);
            }
        }

        let g = best?;
        let local = point(
            (pos.x - g.text_origin.x).max(px(0.)),
            (pos.y - g.text_origin.y).max(px(0.)),
        );
        let vis_byte = match g.wrapped.closest_index_for_position(local, g.line_height) {
            Ok(ix) | Err(ix) => ix,
        };
        Some(g.projection.visual_to_doc(vis_byte))
    }

    /// Handle standard keyboard navigation, editing, and clipboard shortcuts.
    pub fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_been_focused {
            self.has_been_focused = true;
            self.bump_revision();
            self.list_state.remeasure();
        }
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;

        match ks.key.as_str() {
            "left" if ctrl => self.move_word_left(shift, cx),
            "right" if ctrl => self.move_word_right(shift, cx),
            "left" => self.move_left(shift, cx),
            "right" => self.move_right(shift, cx),
            "up" => self.move_up(shift, cx),
            "down" => self.move_down(shift, cx),
            "pageup" => self.page_up(shift, cx),
            "pagedown" => self.page_down(shift, cx),
            "home" if ctrl => self.move_doc_start(shift, cx),
            "end" if ctrl => self.move_doc_end(shift, cx),
            "home" => self.move_line_start(shift, cx),
            "end" => self.move_line_end(shift, cx),
            "backspace" if ctrl => self.delete_word_backward(cx),
            "backspace" => self.backspace(cx),
            "delete" if ctrl => self.delete_word_forward(cx),
            "delete" => self.delete(cx),
            "enter" => self.insert_newline(cx),
            "tab" if shift => self.outdent(cx),
            "tab" => self.indent(cx),
            "z" if ctrl && shift => {
                if self.builtin_history {
                    self.redo(cx);
                }
            }
            "z" if ctrl => {
                if self.builtin_history {
                    self.undo(cx);
                }
            }
            "y" if ctrl => {
                if self.builtin_history {
                    self.redo(cx);
                }
            }
            "a" if ctrl => self.select_all(cx),
            "c" if ctrl => self.copy(cx),
            "x" if ctrl => self.cut(cx),
            "v" if ctrl => self.paste(cx),
            _ => {}
        }
    }

    pub fn move_left(&mut self, shift: bool, cx: &mut Context<Self>) {
        let target = if !shift && !self.selection.is_empty() {
            self.selection.start
        } else {
            let head = self.cursor();
            let line_ix = self.buffer.byte_to_line(head);
            let line_start = self.buffer.line_range(line_ix).start;
            if head == line_start && line_ix > 0 {
                self.buffer.line_range(line_ix - 1).end
            } else {
                let proj = self.projection_for_line(line_ix);
                proj.prev_visible_doc_pos(head, &self.buffer)
            }
        };
        self.apply_move(target, shift, cx);
    }

    pub fn move_right(&mut self, shift: bool, cx: &mut Context<Self>) {
        let target = if !shift && !self.selection.is_empty() {
            self.selection.end
        } else {
            let head = self.cursor();
            let line_ix = self.buffer.byte_to_line(head);
            let line_end = self.buffer.line_range(line_ix).end;
            if head == line_end && line_ix + 1 < self.buffer.line_count() {
                self.buffer.line_range(line_ix + 1).start
            } else {
                let proj = self.projection_for_line(line_ix);
                proj.next_visible_doc_pos(head, &self.buffer)
            }
        };
        self.apply_move(target, shift, cx);
    }

    pub fn move_word_left(&mut self, shift: bool, cx: &mut Context<Self>) {
        let target = self.buffer.prev_word_boundary(self.cursor());
        self.apply_move(target, shift, cx);
    }

    pub fn move_word_right(&mut self, shift: bool, cx: &mut Context<Self>) {
        let target = self.buffer.next_word_boundary(self.cursor());
        self.apply_move(target, shift, cx);
    }

    pub fn move_line_start(&mut self, shift: bool, cx: &mut Context<Self>) {
        let line_ix = self.buffer.byte_to_line(self.cursor());
        let start = self.buffer.line_range(line_ix).start;
        self.apply_move(start, shift, cx);
    }

    pub fn move_line_end(&mut self, shift: bool, cx: &mut Context<Self>) {
        let line_ix = self.buffer.byte_to_line(self.cursor());
        let end = self.buffer.line_range(line_ix).end;
        self.apply_move(end, shift, cx);
    }

    pub fn move_doc_start(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.apply_move(0, shift, cx);
    }

    pub fn move_doc_end(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.apply_move(self.buffer.len(), shift, cx);
    }

    pub fn move_up(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.move_vertical(-1, shift, cx);
    }

    pub fn move_down(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.move_vertical(1, shift, cx);
    }

    pub fn page_up(&mut self, shift: bool, cx: &mut Context<Self>) {
        let step = self
            .visible_line_range()
            .map(|r| r.len().saturating_sub(2).max(1))
            .unwrap_or(16);
        let head = self.cursor();
        let line_ix = self.buffer.byte_to_line(head);
        let col_bytes = head.saturating_sub(self.buffer.line_range(line_ix).start);
        let target_line = line_ix.saturating_sub(step);
        let target_range = self.buffer.line_range(target_line);
        let target = self
            .buffer
            .clamp_char_boundary((target_range.start + col_bytes).min(target_range.end));
        self.apply_move(target, shift, cx);
    }

    pub fn page_down(&mut self, shift: bool, cx: &mut Context<Self>) {
        let step = self
            .visible_line_range()
            .map(|r| r.len().saturating_sub(2).max(1))
            .unwrap_or(16);
        let head = self.cursor();
        let line_ix = self.buffer.byte_to_line(head);
        let col_bytes = head.saturating_sub(self.buffer.line_range(line_ix).start);
        let last_line = self.buffer.line_count().saturating_sub(1);
        let target_line = (line_ix + step).min(last_line);
        let target_range = self.buffer.line_range(target_line);
        let target = self
            .buffer
            .clamp_char_boundary((target_range.start + col_bytes).min(target_range.end));
        self.apply_move(target, shift, cx);
    }

    fn move_vertical(&mut self, delta: isize, shift: bool, cx: &mut Context<Self>) {
        let head = self.cursor();
        let line_ix = self.buffer.byte_to_line(head);
        let col_bytes = head.saturating_sub(self.buffer.line_range(line_ix).start);

        // Try visual geometry first so soft-wrapped lines move naturally.
        let visual_target = {
            let geom = self.geometry.borrow();
            geom.get(&line_ix).and_then(|g| {
                let vis = g.projection.doc_to_visual(head, Bias::Right);
                let pos = g.wrapped.position_for_index(vis, g.line_height)?;
                let target_x = self.goal_x.unwrap_or(pos.x);
                let next_y = pos.y + g.line_height * (delta as f32);
                let line_height = g.line_height;
                let max_y = line_height * ((g.wrapped.wrap_boundaries.len() + 1) as f32);
                if next_y >= px(0.) && next_y < max_y {
                    let vis_next = match g
                        .wrapped
                        .closest_index_for_position(point(target_x, next_y), line_height)
                    {
                        Ok(ix) | Err(ix) => ix,
                    };
                    Some((g.projection.visual_to_doc(vis_next), target_x))
                } else {
                    None
                }
            })
        };

        if let Some((target, gx)) = visual_target {
            self.set_cursor_with_shift(target, shift, true);
            self.goal_x = Some(gx);
            self.reveal_and_notify(line_ix, cx);
            return;
        }

        let target_line = if delta < 0 {
            if line_ix == 0 {
                self.apply_move(0, shift, cx);
                return;
            }
            line_ix - 1
        } else if line_ix + 1 < self.buffer.line_count() {
            line_ix + 1
        } else {
            self.apply_move(self.buffer.len(), shift, cx);
            return;
        };

        let target_range = self.buffer.line_range(target_line);
        let goal_x = self.goal_x;
        let target_byte = {
            let geom = self.geometry.borrow();
            if let (Some(g), Some(gx)) = (geom.get(&target_line), goal_x) {
                let y = if delta < 0 {
                    g.line_height * (g.wrapped.wrap_boundaries.len() as f32)
                } else {
                    px(0.)
                };
                let vis = match g
                    .wrapped
                    .closest_index_for_position(point(gx, y), g.line_height)
                {
                    Ok(ix) | Err(ix) => ix,
                };
                g.projection.visual_to_doc(vis)
            } else {
                self.buffer
                    .clamp_char_boundary((target_range.start + col_bytes).min(target_range.end))
            }
        };

        self.set_cursor_with_shift(target_byte, shift, true);
        self.goal_x = goal_x;
        self.list_state.scroll_to_reveal_item(target_line);
        self.reveal_and_notify(line_ix, cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = 0..self.buffer.len();
        self.selection_reversed = false;
        self.extra_selections.clear();
        self.goal_x = None;
        self.bump_revision();
        self.list_state.remeasure();
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let force = text.len() > 1 || text.contains([' ', '\n', '\t']);
        self.record_history(force);
        self.replace_range(self.selection.clone(), text, cx);
        let line_ix = self.buffer.byte_to_line(self.cursor());
        self.list_state.scroll_to_reveal_item(line_ix);
    }

    pub fn insert_newline(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        if self.smart_lists && self.selection.is_empty() {
            let head = self.cursor();
            let line_ix = self.buffer.byte_to_line(head);
            let line_range = self.buffer.line_range(line_ix);
            let action = match self.syntax.lines.get(line_ix).map(|l| &l.kind) {
                Some(LineKind::TaskItem {
                    list_marker,
                    checkbox_trailing,
                    ..
                }) if head >= checkbox_trailing.end => {
                    if self
                        .buffer
                        .slice(checkbox_trailing.end..line_range.end)
                        .trim()
                        .is_empty()
                    {
                        Some((line_range.clone(), String::new()))
                    } else {
                        let indent = self.buffer.slice(line_range.start..list_marker.start);
                        let bullet = self.buffer.slice(list_marker.clone());
                        Some((head..head, format!("\n{indent}{bullet}[ ] ")))
                    }
                }
                Some(LineKind::ListItem {
                    marker, ordered, ..
                }) if head >= marker.end => {
                    if self
                        .buffer
                        .slice(marker.end..line_range.end)
                        .trim()
                        .is_empty()
                    {
                        Some((line_range.clone(), String::new()))
                    } else {
                        let indent = self.buffer.slice(line_range.start..marker.start);
                        let marker_text = self.buffer.slice(marker.clone());
                        let next_marker = if *ordered {
                            let trimmed = marker_text.trim_end();
                            let delim = trimmed.chars().last().unwrap_or('.');
                            let num_str =
                                &trimmed[..trimmed.len().saturating_sub(delim.len_utf8())];
                            let num = num_str.parse::<usize>().unwrap_or(1);
                            format!("{}{delim} ", num + 1)
                        } else {
                            marker_text.to_owned()
                        };
                        Some((head..head, format!("\n{indent}{next_marker}")))
                    }
                }
                _ => None,
            };
            if let Some((range, replacement)) = action {
                self.record_history(true);
                self.replace_range(range, &replacement, cx);
                let new_line = self.buffer.byte_to_line(self.cursor());
                self.list_state.scroll_to_reveal_item(new_line);
                return;
            }
        }
        self.insert_text("\n", cx);
    }

    pub fn indent(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let head = self.cursor();
        let line_ix = self.buffer.byte_to_line(head);
        let is_list = matches!(
            self.syntax.lines.get(line_ix).map(|l| &l.kind),
            Some(LineKind::ListItem { .. } | LineKind::TaskItem { .. })
        );
        if is_list && self.selection.is_empty() {
            let line_start = self.buffer.line_range(line_ix).start;
            self.record_history(true);
            self.replace_range(line_start..line_start, "  ", cx);
            let target = (head + 2).min(self.buffer.len());
            self.set_selected_range(target..target, cx);
        } else {
            self.insert_text("    ", cx);
        }
    }

    pub fn outdent(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let head = self.cursor();
        let line_ix = self.buffer.byte_to_line(head);
        let line_range = self.buffer.line_range(line_ix);
        let is_list = matches!(
            self.syntax.lines.get(line_ix).map(|l| &l.kind),
            Some(LineKind::ListItem { .. } | LineKind::TaskItem { .. })
        );
        let max_spaces = if is_list { 2 } else { 4 };
        let line_text = self.buffer.slice(line_range.clone());
        let remove = if line_text.starts_with('\t') {
            1
        } else {
            line_text
                .bytes()
                .take(max_spaces)
                .take_while(|b| *b == b' ')
                .count()
        };
        if remove == 0 {
            return;
        }
        self.record_history(true);
        let new_head = head.saturating_sub(remove).max(line_range.start);
        self.replace_range(line_range.start..(line_range.start + remove), "", cx);
        self.set_selected_range(new_head..new_head, cx);
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let range = if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            let head = self.cursor();
            let prev = self.buffer.prev_char_boundary(head);
            prev..head
        };
        if !range.is_empty() {
            self.record_history(range.len() > 1);
            self.replace_range(range, "", cx);
            let line_ix = self.buffer.byte_to_line(self.cursor());
            self.list_state.scroll_to_reveal_item(line_ix);
        }
    }

    pub fn delete_word_backward(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let range = if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            let head = self.cursor();
            let prev = self.buffer.prev_word_boundary(head);
            prev..head
        };
        if !range.is_empty() {
            self.record_history(true);
            self.replace_range(range, "", cx);
        }
    }

    pub fn delete_word_forward(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let range = if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            let head = self.cursor();
            let next = self.buffer.next_word_boundary(head);
            head..next
        };
        if !range.is_empty() {
            self.record_history(true);
            self.replace_range(range, "", cx);
        }
    }

    pub fn delete(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let range = if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            let head = self.cursor();
            let next = self.buffer.next_char_boundary(head);
            head..next
        };
        if !range.is_empty() {
            self.record_history(range.len() > 1);
            self.replace_range(range, "", cx);
        }
    }

    pub fn copy(&self, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            let text = self.buffer.slice(self.selection.clone()).to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if self.readonly || self.selection.is_empty() {
            return;
        }
        self.copy(cx);
        self.record_history(true);
        self.replace_range(self.selection.clone(), "", cx);
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.insert_text(&text, cx);
        }
    }

    fn apply_move(&mut self, target: usize, shift: bool, cx: &mut Context<Self>) {
        let old_line = self.buffer.byte_to_line(self.cursor());
        self.set_cursor_with_shift(target, shift, false);
        let new_line = self.buffer.byte_to_line(self.cursor());
        self.list_state.scroll_to_reveal_item(new_line);
        self.reveal_and_notify(old_line, cx);
    }

    fn reveal_and_notify(&mut self, old_line: usize, cx: &mut Context<Self>) {
        let new_line = self.buffer.byte_to_line(self.cursor());
        self.bump_revision();
        let lo = old_line.min(new_line);
        let hi = old_line.max(new_line) + 1;
        let expanded = self.expand_for_code_block(lo..hi);
        self.list_state.remeasure_items(expanded);
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    fn set_cursor_with_shift(&mut self, target: usize, shift: bool, keep_goal: bool) {
        let target = self.buffer.clamp_char_boundary(target);
        self.extra_selections.clear();
        if !keep_goal {
            self.goal_x = None;
        }
        if shift {
            let anchor = if self.selection_reversed {
                self.selection.end
            } else {
                self.selection.start
            };
            if target < anchor {
                self.selection = target..anchor;
                self.selection_reversed = true;
            } else {
                self.selection = anchor..target;
                self.selection_reversed = false;
            }
        } else {
            self.selection = target..target;
            self.selection_reversed = false;
        }
    }

    fn selection_line_range(&self, sel: &Range<usize>) -> Range<usize> {
        let a = self.buffer.byte_to_line(sel.start);
        let b = self.buffer.byte_to_line(sel.end);
        a..(b + 1)
    }

    fn remeasure_line_union(&self, a: Range<usize>, b: Range<usize>) {
        let lo = a.start.min(b.start);
        let hi = a.end.max(b.end);
        let expanded = self.expand_for_code_block(lo..hi);
        if expanded.start < expanded.end {
            self.list_state.remeasure_items(expanded);
        }
    }

    fn expand_for_code_block(&self, range: Range<usize>) -> Range<usize> {
        let count = self.buffer.line_count();
        let start = range.start.min(count);
        let end = range.end.min(count);
        let mut lo = start;
        let mut hi = end;
        for line_ix in start..end {
            if let Some(syn) = self.syntax.lines.get(line_ix) {
                match &syn.kind {
                    crate::syntax::LineKind::CodeFence { block_lines, .. }
                    | crate::syntax::LineKind::CodeLine { block_lines }
                    | crate::syntax::LineKind::MathFence { block_lines, .. }
                    | crate::syntax::LineKind::MathLine { block_lines }
                    | crate::syntax::LineKind::TableRow { block_lines, .. }
                    | crate::syntax::LineKind::CalloutHeader { block_lines, .. }
                    | crate::syntax::LineKind::CalloutBody { block_lines, .. }
                    | crate::syntax::LineKind::HtmlSvg { block_lines, .. } => {
                        lo = lo.min(block_lines.start);
                        hi = hi.max(block_lines.end.min(count));
                    }
                    _ => {}
                }
            }
        }
        lo..hi
    }

    fn sync_list_after_edit(&mut self, old_line_count: usize) {
        let new_count = self.buffer.line_count();
        if new_count != old_line_count {
            self.list_state.reset(new_count);
            self.geometry.borrow_mut().clear();
        } else {
            let line = self.buffer.byte_to_line(self.cursor());
            let expanded = self.expand_for_code_block(line..(line + 1).min(new_count));
            self.list_state.remeasure_items(expanded);
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Expose active IME marked text range (UTF-8 bytes).
    pub fn marked_range(&self) -> Option<&Range<usize>> {
        self.marked_range.as_ref()
    }
}

impl EntityInputHandler for LiveEditorState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let utf8 = self.buffer.utf16_to_range(&range_utf16);
        *adjusted_range = Some(self.buffer.range_to_utf16(&utf8));
        Some(self.buffer.slice(utf8).to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_to_utf16(&self.selection),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|r| self.buffer.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.take().is_some() {
            self.bump_revision();
            self.list_state.remeasure();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        let range = range_utf16
            .map(|r| self.buffer.utf16_to_range(&r))
            .or_else(|| self.marked_range.take())
            .unwrap_or_else(|| self.selection.clone());
        self.marked_range = None;
        let force = new_text.len() > 1 || new_text.contains([' ', '\n', '\t']);
        self.record_history(force);
        self.replace_range(range, new_text, cx);
        let line_ix = self.buffer.byte_to_line(self.cursor());
        self.list_state.scroll_to_reveal_item(line_ix);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        let range = range_utf16
            .map(|r| self.buffer.utf16_to_range(&r))
            .or_else(|| self.marked_range.take())
            .unwrap_or_else(|| self.selection.clone());

        let old_lines = self.buffer.line_count();
        let inserted = self.buffer.replace_range(range, new_text);
        self.syntax = DocumentSyntax::parse(&self.buffer);

        if new_text.is_empty() {
            self.marked_range = None;
        } else {
            self.marked_range = Some(inserted.clone());
        }

        if let Some(rel_utf16) = new_selected_range_utf16 {
            let rel_start = self
                .buffer
                .utf16_to_offset(self.buffer.offset_to_utf16(inserted.start) + rel_utf16.start);
            let rel_end = self
                .buffer
                .utf16_to_offset(self.buffer.offset_to_utf16(inserted.start) + rel_utf16.end);
            self.selection = rel_start..rel_end;
        } else {
            self.selection = inserted.end..inserted.end;
        }
        self.selection_reversed = false;
        self.goal_x = None;

        self.sync_list_after_edit(old_lines);
        self.bump_revision();
        cx.emit(LiveEvent::Change);
        cx.emit(LiveEvent::CursorMoved);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.buffer.utf16_to_range(&range_utf16);
        let line_ix = self.buffer.byte_to_line(range.start);
        let geom = self.geometry.borrow();
        if let Some(g) = geom.get(&line_ix) {
            let vis = g.projection.doc_to_visual(range.start, Bias::Left);
            if let Some(pos) = g.wrapped.position_for_index(vis, g.line_height) {
                return Some(Bounds::new(
                    point(g.text_origin.x + pos.x, g.text_origin.y + pos.y),
                    size(px(2.), g.line_height),
                ));
            }
        }
        Some(Bounds::new(
            element_bounds.origin,
            size(px(2.), px(self.theme.line_height_for(self.theme.font_size))),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self.doc_offset_for_point(pos)?;
        Some(self.buffer.offset_to_utf16(byte))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.buffer.utf16_to_range(&range_utf16);
        self.set_selected_range(range, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.offset_to_utf16(self.buffer.len()))
    }
}
