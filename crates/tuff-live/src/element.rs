//! GPUI element rendering a [`LiveEditorState`] using `gpui::list` + `WrappedLine`.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    div, fill, list, point, px, size, App, AvailableSpace, Bounds, DispatchPhase, Element,
    ElementId, ElementInputHandler, Entity, Focusable, Font, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, SharedString, StrikethroughStyle, Styled,
    StyledText, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine,
};

use crate::highlight::CodeHighlightSpan;
use crate::projection::{AtomKind, Bias, LineProjection, MapSegment};
use crate::state::{LineGeometryCache, LiveEditorState, PaintedLineGeometry};
use crate::syntax::{
    parse_table_cells, scan_inlines, CalloutKind, InlineSpan, LineKind, TableAlign,
};
use crate::theme::LiveTheme;

fn callout_color(kind: CalloutKind, theme: &LiveTheme) -> gpui_kit::Hsla {
    let dark = theme.background.l < 0.5;
    match (kind, dark) {
        (CalloutKind::Note | CalloutKind::Info, true) => gpui_kit::rgb(0x6fa8dc).into(),
        (CalloutKind::Note | CalloutKind::Info, false) => gpui_kit::rgb(0x286299).into(),
        (CalloutKind::Tip, true) => gpui_kit::rgb(0x7cc48a).into(),
        (CalloutKind::Tip, false) => gpui_kit::rgb(0x2c733a).into(),
        (CalloutKind::Warning, true) => gpui_kit::rgb(0xe0b25a).into(),
        (CalloutKind::Warning, false) => gpui_kit::rgb(0x9a6400).into(),
        (CalloutKind::Caution, true) => gpui_kit::rgb(0xe06c75).into(),
        (CalloutKind::Caution, false) => gpui_kit::rgb(0xb02a37).into(),
        (CalloutKind::Important, true) => gpui_kit::rgb(0xb589d6).into(),
        (CalloutKind::Important, false) => gpui_kit::rgb(0x6b3fa0).into(),
        (CalloutKind::Quote, _) => theme.muted_marker,
    }
}

/// Virtualized Obsidian-style live-preview Markdown editor element.
pub struct LiveEditor {
    state: Entity<LiveEditorState>,
    caret_override: Option<usize>,
    content_width: Option<f32>,
    content_centered: bool,
    padding_override: Option<(f32, f32)>,
}

impl LiveEditor {
    /// Wrap a [`LiveEditorState`] entity for rendering.
    pub fn new(state: Entity<LiveEditorState>) -> Self {
        Self {
            state,
            caret_override: None,
            content_width: None,
            content_centered: false,
            padding_override: None,
        }
    }

    /// Override the document byte offset where the caret is painted (e.g. Vim block cursor
    /// inside an inclusive visual selection).
    pub fn caret_override(mut self, offset: Option<usize>) -> Self {
        self.caret_override = offset;
        self
    }

    /// Constrain and optionally center the text column inside each virtualized line row
    /// while keeping mouse capture, drag selection, and scrolling across the full editor pane.
    pub fn content_column(mut self, width: Option<f32>, centered: bool) -> Self {
        self.content_width = width;
        self.content_centered = centered;
        self
    }

    /// Override the horizontal and vertical padding applied inside the scrollable list.
    pub fn content_padding(mut self, horizontal: f32, vertical: f32) -> Self {
        self.padding_override = Some((horizontal, vertical));
        self
    }
}

impl IntoElement for LiveEditor {
    type Element = LiveEditorRoot;

    fn into_element(self) -> Self::Element {
        LiveEditorRoot {
            state: self.state,
            caret_override: self.caret_override,
            content_width: self.content_width,
            content_centered: self.content_centered,
            padding_override: self.padding_override,
        }
    }
}

pub struct LiveEditorRoot {
    state: Entity<LiveEditorState>,
    caret_override: Option<usize>,
    content_width: Option<f32>,
    content_centered: bool,
    padding_override: Option<(f32, f32)>,
}

impl IntoElement for LiveEditorRoot {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiveEditorRoot {
    type RequestLayoutState = gpui_kit::AnyElement;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("tuff-live-editor-root".into()))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state_for_list = self.state.clone();
        let (list_state, theme, focus_handle, hovered_link, root_bounds) = {
            self.state.update(cx, |s, _| s.sync_widget_revision());
            let s = self.state.read(cx);
            let hover = s
                .hovered_link()
                .map(|(url, is_wiki, pos)| (url.to_owned(), is_wiki, pos));
            (
                s.list_state(),
                s.theme().clone(),
                s.focus_handle(cx),
                hover,
                s.last_bounds,
            )
        };

        let state_down = self.state.clone();
        let state_move = self.state.clone();
        let state_up = self.state.clone();
        let state_key = self.state.clone();

        let (pad_x, pad_top, pad_bottom) = self
            .padding_override
            .map(|(x, y)| (x, y, y))
            .unwrap_or((theme.padding_x, theme.padding_y, theme.padding_y));
        let content_width = self.content_width;
        let content_centered = self.content_centered;

        let caret_override = self.caret_override;
        let list_elem = list(list_state, move |line_ix, window, cx| {
            render_line_row(
                &state_for_list,
                line_ix,
                caret_override,
                content_width,
                content_centered,
                pad_x,
                window,
                cx,
            )
        })
        .size_full()
        .pt(px(pad_top))
        .pb(px(pad_bottom));

        let mut root_div = div()
            .id("tuff-live-editor")
            .track_focus(&focus_handle)
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_key_down(move |event, window, cx| {
                state_key.update(cx, |s, cx| {
                    s.handle_key_down(event, window, cx);
                });
            })
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    let shift = event.modifiers.shift;
                    let open_link = event.modifiers.control || event.modifiers.platform;
                    let pos = event.position;
                    let click_count = event.click_count;
                    state_down.update(cx, |s, cx| {
                        s.mouse_down_click(pos, shift, open_link, click_count, window, cx);
                    });
                },
            )
            .on_mouse_move(move |event: &MouseMoveEvent, _window, cx| {
                let pos = event.position;
                let ctrl = event.modifiers.control || event.modifiers.platform;
                let dragging = event.pressed_button == Some(MouseButton::Left);
                if !dragging {
                    state_move.update(cx, |s, cx| {
                        s.update_hover(pos, ctrl, cx);
                    });
                }
            })
            .on_mouse_up(
                MouseButton::Left,
                move |_event: &MouseUpEvent, _window, cx| {
                    state_up.update(cx, |s, cx| {
                        s.mouse_up(cx);
                    });
                },
            )
            .on_mouse_up_out(MouseButton::Left, {
                let state_up_out = self.state.clone();
                move |_event: &MouseUpEvent, _window, cx| {
                    state_up_out.update(cx, |s, cx| {
                        s.mouse_up(cx);
                    });
                }
            })
            .child(list_elem);

        if let Some((url, is_wikilink, screen_pos)) = hovered_link {
            root_div = root_div.cursor_pointer();
            let rel_x = (screen_pos.x - root_bounds.origin.x + px(12.))
                .max(px(4.))
                .min((root_bounds.size.width - px(240.)).max(px(4.)));
            let rel_y = (screen_pos.y - root_bounds.origin.y + px(18.))
                .max(px(4.))
                .min((root_bounds.size.height - px(28.)).max(px(4.)));
            let label = if is_wikilink {
                format!("Ctrl+Click → [[{url}]]")
            } else {
                format!("Ctrl+Click → {url}")
            };
            root_div = root_div.child(
                div()
                    .absolute()
                    .left(rel_x)
                    .top(rel_y)
                    .px(px(8.))
                    .py(px(3.))
                    .bg(theme.code_bg)
                    .border_1()
                    .border_color(theme.hr)
                    .text_size(px((theme.font_size - 2.).max(10.)))
                    .text_color(theme.foreground)
                    .debug_selector(|| "live-link-tooltip".to_owned())
                    .child(label),
            );
        } else {
            root_div = root_div.cursor_text();
        }

        let mut container = root_div.into_any_element();

        let layout_id = container.request_layout(window, cx);
        (layout_id, container)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Record root bounds and clear stale geometry entries before lines prepaint.
        self.state.update(cx, |s, _cx| {
            let width_changed = s.last_bounds.size.width > px(0.)
                && (s.last_bounds.size.width - bounds.size.width).abs() > px(0.5);
            let content_width_changed = match (s.last_content_width, self.content_width) {
                (Some(a), Some(b)) => (a - b).abs() > 0.5,
                (a, b) => a.is_some() != b.is_some(),
            };
            s.last_bounds = bounds;
            s.last_content_width = self.content_width;
            s.geometry_cache().borrow_mut().clear();
            if width_changed || content_width_changed {
                s.list_state().remeasure();
            }
        });
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        child.prepaint(window, cx);
        Some(hitbox)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.state.read(cx).focus_handle(cx);
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.state.clone()),
            cx,
        );
        let state_drag_move = self.state.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || !state_drag_move.read(cx).is_dragging() {
                return;
            }
            if event.pressed_button == Some(MouseButton::Left) {
                let pos = event.position;
                state_drag_move.update(cx, |s, cx| {
                    s.mouse_move(pos, cx);
                });
            } else {
                state_drag_move.update(cx, |s, cx| {
                    s.mouse_up(cx);
                });
            }
        });
        let state_drag_up = self.state.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !state_drag_up.read(cx).is_dragging()
            {
                return;
            }
            state_drag_up.update(cx, |s, cx| {
                s.mouse_up(cx);
            });
        });
        child.paint(window, cx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_line_row(
    state: &Entity<LiveEditorState>,
    line_ix: usize,
    caret_override: Option<usize>,
    content_width: Option<f32>,
    content_centered: bool,
    pad_x: f32,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::AnyElement {
    let (
        proj,
        theme,
        geometry,
        focused,
        selection,
        selection_reversed,
        extra_selections,
        marked,
        search_matches,
        search_current,
        doc_range,
        provider,
        fallback_width,
        code_highlights,
    ) = {
        let s = state.read(cx);
        if line_ix >= s.buffer().line_count() {
            return div().into_any_element();
        }
        let proj = s.projection_for_line(line_ix);
        let doc_range = proj.doc_range.clone();
        let theme = s.theme().clone();
        let fallback_width = if let Some(col_w) = content_width {
            px(col_w)
        } else {
            let inner_w = s.last_bounds.size.width - px(pad_x * 2.);
            if inner_w > px(40.) {
                inner_w
            } else {
                window.viewport_size().width - px(pad_x * 2.)
            }
        };
        let code_highlights =
            if !proj.hide_entire_line && matches!(proj.kind, LineKind::CodeLine { .. }) {
                match (s.code_highlighter(), s.code_line_language(line_ix)) {
                    (Some(hl), Some(lang)) => hl.highlight_line(&lang, &proj.visual_text),
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            };
        (
            proj,
            theme,
            s.geometry_cache(),
            s.focus_handle(cx).is_focused(window),
            s.selected_range(),
            s.is_selection_reversed(),
            s.extra_selections().to_vec(),
            s.marked_range().cloned(),
            s.search_matches().to_vec(),
            s.search_current(),
            doc_range,
            s.widget_provider().cloned(),
            fallback_width,
            code_highlights,
        )
    };
    let extra_widget = provider.and_then(|p| {
        let widget_input = {
            let s = state.read(cx);
            let line_syntax = s.syntax().lines.get(line_ix)?;
            let active = s.is_line_or_block_active(line_ix);
            let (block_lang, block_body) = s.block_body_and_lang(line_ix);
            let needs_math = p.handles_math()
                && matches!(
                    line_syntax.kind,
                    LineKind::MathSingleLine { .. } | LineKind::MathFence { .. }
                );
            let needs_code = matches!(line_syntax.kind, LineKind::CodeFence { .. })
                && block_lang.is_some_and(|lang| p.handles_code_fence(lang));
            let needs_image = p.handles_images()
                && (matches!(line_syntax.kind, LineKind::HtmlSvg { closed: true, .. })
                    || line_syntax
                        .inlines
                        .iter()
                        .any(|sp| matches!(sp, crate::syntax::InlineSpan::Image { .. })));
            if !needs_math && !needs_code && !needs_image {
                None
            } else {
                Some((
                    s.value().to_owned(),
                    line_syntax.clone(),
                    active,
                    block_lang.map(str::to_owned),
                    block_body.map(str::to_owned),
                ))
            }
        }?;
        let (source, line_syntax, active, block_lang, block_body) = widget_input;
        let ctx = crate::widget::BlockWidgetContext {
            line_index: line_ix,
            doc_range,
            source: &source,
            line_syntax: &line_syntax,
            active,
            block_lang: block_lang.as_deref(),
            block_body: block_body.as_deref(),
            max_width: fallback_width.as_f32().max(120.),
        };
        p.render_block(ctx, window, cx)
    });

    let collapsed = proj.hide_entire_line;
    let table_data = if collapsed {
        if let LineKind::TableRow {
            block_lines,
            row_index: 0,
            alignments,
        } = &proj.kind
        {
            let s = state.read(cx);
            let source = s.value();
            let col_count = alignments.len();
            let mut rows: Vec<(bool, Vec<(usize, String)>)> = Vec::new();
            for row_ix in block_lines.clone() {
                if row_ix == block_lines.start + 1 {
                    // Skip delimiter row (`| --- |`).
                    continue;
                }
                let Some(row_syn) = s.syntax().lines.get(row_ix) else {
                    continue;
                };
                let row_text = &source[row_syn.doc_range.clone()];
                let parsed = parse_table_cells(row_text, row_syn.doc_range.start);
                let mut cells = Vec::with_capacity(col_count);
                for c in 0..col_count {
                    if let Some(range) = parsed.get(c) {
                        cells.push((range.start, source[range.clone()].to_owned()));
                    } else {
                        cells.push((row_syn.doc_range.end, String::new()));
                    }
                }
                rows.push((row_ix == block_lines.start, cells));
            }
            Some((rows, alignments.clone()))
        } else {
            None
        }
    } else {
        None
    };

    let table_theme = theme.clone();
    let line_elem = LiveLineElement {
        line_ix,
        proj,
        theme,
        geometry,
        fallback_width,
        focused,
        selection,
        selection_reversed,
        extra_selections,
        caret_override,
        marked,
        search_matches,
        search_current,
        code_highlights,
    };

    let wrap_row = |inner: gpui_kit::AnyElement| -> gpui_kit::AnyElement {
        let mut row = div().w_full().px(px(pad_x)).flex();
        if let Some(col_w) = content_width {
            if content_centered {
                row = row.justify_center();
            }
            row.child(div().w(px(col_w)).min_w(px(0.)).child(inner))
                .into_any_element()
        } else {
            row.child(div().flex_1().min_w(px(0.)).child(inner))
                .into_any_element()
        }
    };

    if let Some((rows, alignments)) = table_data {
        let table_el = render_gfm_table(state, rows, &alignments, &table_theme);
        return wrap_row(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(line_elem)
                .child(table_el)
                .into_any_element(),
        );
    }

    if let Some(widget) = extra_widget {
        let widget_el = if collapsed {
            let state_click = state.clone();
            div()
                .w_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    state_click.update(cx, |s, cx| s.focus_line(line_ix, window, cx));
                    cx.stop_propagation();
                })
                .child(widget)
                .into_any_element()
        } else {
            widget
        };
        wrap_row(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(line_elem)
                .child(widget_el)
                .into_any_element(),
        )
    } else {
        wrap_row(line_elem.into_any_element())
    }
}

fn render_gfm_table(
    state: &Entity<LiveEditorState>,
    rows: Vec<(bool, Vec<(usize, String)>)>,
    alignments: &[TableAlign],
    theme: &LiveTheme,
) -> gpui_kit::AnyElement {
    let outer_border = theme.hr.opacity(0.45);
    let header_border = theme.hr.opacity(0.65);
    let row_border = theme.hr.opacity(0.28);
    let zebra_bg = theme.code_bg.opacity(0.32);

    let col_count = alignments.len();
    let mut max_chars = vec![4usize; col_count];
    for (_, cells) in &rows {
        for (col_idx, (_, cell_text)) in cells.iter().enumerate() {
            if let Some(slot) = max_chars.get_mut(col_idx) {
                *slot = (*slot).max(cell_text.chars().count());
            }
        }
    }
    let col_weights: Vec<f32> = max_chars
        .into_iter()
        .map(|len| len.clamp(8, 44) as f32)
        .collect();

    let mut table = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .my(px(4.))
        .border_1()
        .border_color(outer_border)
        .flex()
        .flex_col()
        .debug_selector(|| "live-table-widget".to_owned());

    let mut body_idx = 0usize;
    for (row_pos, (is_header, cells)) in rows.into_iter().enumerate() {
        let mut row_el = div().w_full().min_w_0().flex().flex_row().items_stretch();
        if is_header {
            row_el = row_el
                .bg(theme.code_bg)
                .border_b_1()
                .border_color(header_border);
        } else {
            if body_idx % 2 == 1 {
                row_el = row_el.bg(zebra_bg);
            }
            if row_pos > 1 {
                row_el = row_el.border_t_1().border_color(row_border);
            }
            body_idx += 1;
        }
        for (col_idx, (doc_start, cell_text)) in cells.into_iter().enumerate() {
            let align = alignments.get(col_idx).copied().unwrap_or(TableAlign::Left);
            let weight = col_weights.get(col_idx).copied().unwrap_or(12.0);
            let state_click = state.clone();
            let mut cell = div()
                .flex_basis(px(0.))
                .flex_grow(weight)
                .min_w_0()
                .overflow_hidden()
                .px(px(10.))
                .py(px(5.))
                .flex()
                .flex_col()
                .justify_center()
                .cursor_pointer()
                .text_size(px(theme.font_size))
                .line_height(px(theme.line_height_for(theme.font_size)))
                .text_color(theme.foreground)
                .debug_selector(move || format!("live-table-cell-{row_pos}-{col_idx}"))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    state_click.update(cx, |s, cx| s.focus_offset(doc_start, window, cx));
                    cx.stop_propagation();
                });
            cell = match align {
                TableAlign::Left => cell.text_left(),
                TableAlign::Center => cell.text_center(),
                TableAlign::Right => cell.text_right(),
            };
            if col_idx > 0 {
                cell = cell.border_l_1().border_color(row_border);
            }
            cell = cell.child(render_table_cell(&cell_text, theme, is_header));
            row_el = row_el.child(cell);
        }
        table = table.child(row_el);
    }

    table.into_any_element()
}

fn render_table_cell(raw: &str, theme: &LiveTheme, is_header: bool) -> gpui_kit::AnyElement {
    let spans = scan_inlines(raw, 0);
    let mut plain = String::with_capacity(raw.len());
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut cursor = 0usize;

    let push_hl = |highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
                   range: Range<usize>,
                   style: HighlightStyle| {
        if !range.is_empty() {
            highlights.push((range, style));
        }
    };

    for sp in spans {
        let full = sp.full_range().clone();
        if full.start > cursor {
            let chunk = &raw[cursor..full.start];
            let s = plain.len();
            plain.push_str(chunk);
            if is_header {
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                );
            }
        }
        match sp {
            InlineSpan::BoldItalic { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Bold { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Italic { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Strike { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        strikethrough: Some(StrikethroughStyle {
                            color: Some(theme.foreground),
                            thickness: px(1.),
                        }),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Code { content, .. } => {
                let s = plain.len();
                let unescaped = raw[content].replace(r"\|", "|");
                plain.push_str(&unescaped);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        color: Some(theme.code_fg),
                        background_color: Some(theme.code_bg),
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Highlight { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        background_color: Some(theme.highlight_bg),
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Link { label, .. } => {
                let s = plain.len();
                plain.push_str(&raw[label]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        color: Some(theme.link),
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        underline: Some(UnderlineStyle {
                            color: Some(theme.link),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::WikiLink { target, alias, .. } => {
                let shown = alias.unwrap_or(target);
                let s = plain.len();
                plain.push_str(&raw[shown]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        color: Some(theme.link),
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        underline: Some(UnderlineStyle {
                            color: Some(theme.link),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Math { content, .. } => {
                let s = plain.len();
                plain.push_str(&raw[content]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        color: Some(theme.code_fg),
                        font_style: Some(FontStyle::Italic),
                        font_weight: is_header.then_some(FontWeight::BOLD),
                        ..Default::default()
                    },
                );
            }
            InlineSpan::Escape { slash, .. } => {
                let s = plain.len();
                plain.push_str(&raw[slash.end..full.end]);
                if is_header {
                    push_hl(
                        &mut highlights,
                        s..plain.len(),
                        HighlightStyle {
                            font_weight: Some(FontWeight::BOLD),
                            ..Default::default()
                        },
                    );
                }
            }
            InlineSpan::Image { alt, .. } => {
                let s = plain.len();
                plain.push_str(&raw[alt]);
                push_hl(
                    &mut highlights,
                    s..plain.len(),
                    HighlightStyle {
                        color: Some(theme.muted_marker),
                        ..Default::default()
                    },
                );
            }
        }
        cursor = full.end;
    }
    if cursor < raw.len() {
        let s = plain.len();
        plain.push_str(&raw[cursor..]);
        if is_header {
            push_hl(
                &mut highlights,
                s..plain.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            );
        }
    }

    let inner = if plain.is_empty() {
        div().child(" ").into_any_element()
    } else if highlights.is_empty() {
        div().w_full().min_w_0().child(plain).into_any_element()
    } else {
        StyledText::new(plain)
            .with_highlights(highlights)
            .into_any_element()
    };
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(inner)
        .into_any_element()
}

struct LiveLineElement {
    line_ix: usize,
    proj: Arc<LineProjection>,
    theme: LiveTheme,
    geometry: LineGeometryCache,
    fallback_width: Pixels,
    focused: bool,
    selection: Range<usize>,
    selection_reversed: bool,
    extra_selections: Vec<Range<usize>>,
    caret_override: Option<usize>,
    marked: Option<Range<usize>>,
    search_matches: Vec<Range<usize>>,
    search_current: Option<usize>,
    code_highlights: Vec<CodeHighlightSpan>,
}

struct LinePrepaint {
    wrapped: WrappedLine,
    line_height: Pixels,
    text_origin: Point<Pixels>,
    font_size: f32,
    indent_px: f32,
    checkbox_hit: Option<(Bounds<Pixels>, usize)>,
}

impl IntoElement for LiveLineElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl LiveLineElement {
    fn font_size(&self) -> f32 {
        match self.proj.kind {
            LineKind::Heading { level, .. } => self.theme.heading_font_size(level),
            _ => self.theme.font_size,
        }
    }

    fn indent_px(&self) -> f32 {
        match &self.proj.kind {
            LineKind::Quote { depth, .. } => (*depth as f32) * 14.0,
            LineKind::ListItem { indent, .. } | LineKind::TaskItem { indent, .. } => {
                (*indent as f32) * 8.0
            }
            LineKind::CalloutHeader { .. } | LineKind::CalloutBody { .. } => 14.0,
            LineKind::CodeLine { .. }
            | LineKind::CodeFence { .. }
            | LineKind::MathFence { .. }
            | LineKind::MathLine { .. }
            | LineKind::MathSingleLine { .. }
            | LineKind::TableRow { .. }
            | LineKind::HtmlSvg { .. } => 12.0,
            _ => 0.0,
        }
    }

    fn right_pad_px(&self) -> f32 {
        if self.proj.code_block.is_some() || self.proj.callout.is_some() {
            12.0
        } else {
            0.0
        }
    }

    fn vertical_padding(&self) -> (f32, f32) {
        if let Some(edge) = &self.proj.code_block {
            (
                if edge.is_first_visible { 6.0 } else { 0.0 },
                if edge.is_last_visible { 6.0 } else { 0.0 },
            )
        } else if let Some(co) = &self.proj.callout {
            (
                if co.is_first { 6.0 } else { 0.0 },
                if co.is_last { 6.0 } else { 0.0 },
            )
        } else {
            (0.0, 0.0)
        }
    }
}

fn default_text_run(theme: &LiveTheme, len: usize) -> TextRun {
    TextRun {
        len,
        font: Font {
            family: theme.font_family.clone().into(),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        },
        color: theme.foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn styled_text_run(
    theme: &LiveTheme,
    len: usize,
    style: &crate::projection::SpanStyle,
    is_code_block_line: bool,
) -> TextRun {
    let family = if style.code {
        theme.mono_font_family.clone()
    } else {
        theme.font_family.clone()
    };
    let weight = if style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let font_style = if style.italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    let color = if style.muted_marker {
        theme.muted_marker
    } else if let Some(ck) = style.callout_accent {
        callout_color(ck, theme)
    } else if style.link {
        theme.link
    } else if style.code {
        theme.code_fg
    } else {
        theme.foreground
    };
    let background_color = if style.highlight {
        Some(theme.highlight_bg)
    } else if style.code && !style.muted_marker && !is_code_block_line {
        Some(theme.code_bg)
    } else {
        None
    };
    let underline = if style.link {
        Some(UnderlineStyle {
            color: Some(theme.link),
            thickness: px(1.),
            wavy: false,
        })
    } else {
        None
    };
    let strikethrough = if style.strike {
        Some(StrikethroughStyle {
            color: Some(color),
            thickness: px(1.),
        })
    } else {
        None
    };
    TextRun {
        len,
        font: Font {
            family: family.into(),
            features: Default::default(),
            fallbacks: None,
            weight,
            style: font_style,
        },
        color,
        background_color,
        underline,
        strikethrough,
    }
}

fn shape_line_for(
    proj: &LineProjection,
    theme: &LiveTheme,
    font_size: f32,
    wrap_width: Pixels,
    code_highlights: &[CodeHighlightSpan],
    window: &mut Window,
) -> (WrappedLine, Pixels) {
    let line_height = px(theme.line_height_for(font_size));

    let is_code_block_line = matches!(
        proj.kind,
        LineKind::CodeLine { .. }
            | LineKind::CodeFence { .. }
            | LineKind::MathFence { .. }
            | LineKind::MathLine { .. }
            | LineKind::MathSingleLine { .. }
            | LineKind::TableRow { .. }
    );
    let (text, runs) = if proj.visual_text.is_empty() {
        // Shape a single space on empty lines so WrappedLine has valid line metrics
        // without exposing visible characters.
        let run = TextRun {
            len: 1,
            font: Font {
                family: theme.font_family.clone().into(),
                features: Default::default(),
                fallbacks: None,
                weight: FontWeight::NORMAL,
                style: FontStyle::Normal,
            },
            color: gpui_kit::transparent_black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        (SharedString::from(" "), vec![run])
    } else if !code_highlights.is_empty() {
        let total = proj.visual_text.len();
        let mut runs = Vec::with_capacity(code_highlights.len() * 2 + 1);
        let mut cursor = 0usize;
        let mono_run = |len: usize, color: gpui_kit::Hsla, bold: bool, italic: bool| TextRun {
            len,
            font: Font {
                family: theme.mono_font_family.clone().into(),
                features: Default::default(),
                fallbacks: None,
                weight: if bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                },
                style: if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
            },
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        for span in code_highlights {
            let start = span.range.start.max(cursor).min(total);
            let end = span.range.end.max(start).min(total);
            if !proj.visual_text.is_char_boundary(start) || !proj.visual_text.is_char_boundary(end)
            {
                continue;
            }
            if start > cursor {
                runs.push(mono_run(start - cursor, theme.code_fg, false, false));
            }
            if end > start {
                runs.push(mono_run(end - start, span.color, span.bold, span.italic));
                cursor = end;
            }
        }
        if cursor < total {
            runs.push(mono_run(total - cursor, theme.code_fg, false, false));
        }
        (SharedString::from(proj.visual_text.clone()), runs)
    } else {
        let mut runs = Vec::with_capacity(proj.styled_spans.len().max(1));
        let mut cursor = 0usize;
        for sp in &proj.styled_spans {
            if sp.visual.start > cursor {
                runs.push(default_text_run(theme, sp.visual.start - cursor));
            }
            runs.push(styled_text_run(
                theme,
                sp.visual.len(),
                &sp.style,
                is_code_block_line,
            ));
            cursor = sp.visual.end;
        }
        if cursor < proj.visual_text.len() {
            runs.push(default_text_run(theme, proj.visual_text.len() - cursor));
        }
        (SharedString::from(proj.visual_text.clone()), runs)
    };

    let shaped = window
        .text_system()
        .shape_text(
            text,
            px(font_size),
            &runs,
            Some(wrap_width.max(px(40.))),
            None,
        )
        .ok()
        .and_then(|mut lines| lines.drain(..).next());

    if let Some(wrapped) = shaped {
        (wrapped, line_height)
    } else {
        // Fallback when text system fails to shape (rare edge case).
        let fallback_run = default_text_run(theme, 1);
        let mut lines = window
            .text_system()
            .shape_text(
                SharedString::from(" "),
                px(font_size),
                &[fallback_run],
                None,
                None,
            )
            .unwrap_or_default();
        (lines.remove(0), line_height)
    }
}

type MeasuredLineCache = Rc<RefCell<Option<(Pixels, WrappedLine, Pixels)>>>;

impl Element for LiveLineElement {
    type RequestLayoutState = MeasuredLineCache;
    type PrepaintState = Option<LinePrepaint>;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Integer(self.line_ix as u64))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = gpui_kit::Style::default();
        style.size.width = gpui_kit::relative(1.).into();
        let measured: MeasuredLineCache = Rc::new(RefCell::new(None));

        if self.proj.hide_entire_line {
            style.size.height = px(0.).into();
            return (window.request_layout(style, [], cx), measured);
        }

        let font_size = self.font_size();
        let indent_px = self.indent_px();
        let right_pad_px = self.right_pad_px();
        let (top_pad, bottom_pad) = self.vertical_padding();
        let extra_bottom = if self.theme.heading_rules
            && matches!(self.proj.kind, LineKind::Heading { level: 1 | 2, .. })
        {
            px(4.)
        } else {
            px(0.)
        };
        let fallback_width = self.fallback_width.max(px(120.));
        let proj = self.proj.clone();
        let theme = self.theme.clone();
        let code_highlights = self.code_highlights.clone();
        let cache = measured.clone();

        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let row_w = known_dimensions
                    .width
                    .or(match available_space.width {
                        AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(fallback_width);
                let wrap_width = (row_w - px(indent_px + right_pad_px)).max(px(40.));
                let (wrapped, line_height) = shape_line_for(
                    &proj,
                    &theme,
                    font_size,
                    wrap_width,
                    &code_highlights,
                    window,
                );
                let height =
                    wrapped.size(line_height).height + px(top_pad + bottom_pad) + extra_bottom;
                *cache.borrow_mut() = Some((wrap_width, wrapped, line_height));
                size(row_w, height)
            },
        );
        (layout_id, measured)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if self.proj.hide_entire_line {
            return None;
        }
        let font_size = self.font_size();
        let indent_px = self.indent_px();
        let right_pad_px = self.right_pad_px();
        let (top_pad, _bottom_pad) = self.vertical_padding();
        let text_origin = point(
            bounds.origin.x + px(indent_px),
            bounds.origin.y + px(top_pad),
        );
        let wrap_width = (bounds.size.width - px(indent_px + right_pad_px)).max(px(40.));
        let cached = state.borrow_mut().take();
        let (wrapped, line_height) = match cached {
            Some((cached_w, wrapped, line_height)) if (cached_w - wrap_width).abs() < px(0.5) => {
                (wrapped, line_height)
            }
            _ => shape_line_for(
                &self.proj,
                &self.theme,
                font_size,
                wrap_width,
                &self.code_highlights,
                window,
            ),
        };

        // Compute clickable checkbox hitbox if this is a task item.
        let checkbox_hit = self.proj.checkbox_doc_offset.and_then(|offset| {
            let cb_seg = self.proj.segments.iter().find(|seg| match seg {
                MapSegment::Atom {
                    kind: AtomKind::Checkbox { .. },
                    ..
                } => true,
                MapSegment::Visible { doc, .. } => doc.start <= offset && offset < doc.end,
                _ => false,
            })?;
            let (vis_start, vis_end) = match cb_seg {
                MapSegment::Atom { visual, .. } => (visual.start, visual.end),
                MapSegment::Visible { doc, visual } => {
                    let rel = offset.saturating_sub(doc.start);
                    (visual.start + rel, (visual.start + rel + 3).min(visual.end))
                }
                MapSegment::Hidden { .. } => return None,
            };
            let p1 = wrapped.position_for_index(vis_start, line_height)?;
            let p2 = wrapped
                .position_for_index(vis_end, line_height)
                .unwrap_or(point(p1.x + px(font_size), p1.y));
            let w = (p2.x - p1.x).max(px(font_size + 4.));
            Some((
                Bounds::new(
                    point(text_origin.x + p1.x - px(2.), text_origin.y + p1.y),
                    size(w + px(4.), line_height),
                ),
                offset,
            ))
        });

        self.geometry.borrow_mut().insert(
            self.line_ix,
            PaintedLineGeometry {
                bounds,
                text_origin,
                line_height,
                wrapped: (*wrapped).clone(),
                projection: self.proj.clone(),
                checkbox_hit,
            },
        );

        Some(LinePrepaint {
            wrapped,
            line_height,
            text_origin,
            font_size,
            indent_px,
            checkbox_hit,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(data) = prepaint.as_ref() else {
            return;
        };

        // Obsidian callout background, 3px colored left bar, and subtle frame borders.
        if let Some(co) = &self.proj.callout {
            let accent = callout_color(co.kind, &self.theme);
            let border = accent.opacity(0.28);
            window.paint_quad(fill(bounds, accent.opacity(0.11)));
            window.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(3.), bounds.size.height)),
                accent,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.right() - px(1.), bounds.origin.y),
                    size(px(1.), bounds.size.height),
                ),
                border,
            ));
            if co.is_first {
                window.paint_quad(fill(
                    Bounds::new(bounds.origin, size(bounds.size.width, px(1.))),
                    border,
                ));
            }
            if co.is_last {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, bounds.bottom() - px(1.)),
                        size(bounds.size.width, px(1.)),
                    ),
                    border,
                ));
            }
        }

        // Code block background, subtle 1px frame border, and optional language badge.
        if let Some(edge) = &self.proj.code_block {
            window.paint_quad(fill(bounds, self.theme.code_bg));
            let border = self.theme.hr.opacity(0.45);
            window.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(1.), bounds.size.height)),
                border,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.right() - px(1.), bounds.origin.y),
                    size(px(1.), bounds.size.height),
                ),
                border,
            ));
            if edge.is_first_visible {
                window.paint_quad(fill(
                    Bounds::new(bounds.origin, size(bounds.size.width, px(1.))),
                    border,
                ));
            }
            if edge.is_last_visible {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, bounds.bottom() - px(1.)),
                        size(bounds.size.width, px(1.)),
                    ),
                    border,
                ));
            }
            if let Some(lang) = &edge.lang_badge {
                let badge_size = (self.theme.font_size - 2.0).max(10.0);
                let badge_run = TextRun {
                    len: lang.len(),
                    font: Font {
                        family: self.theme.mono_font_family.clone().into(),
                        features: Default::default(),
                        fallbacks: None,
                        weight: FontWeight::NORMAL,
                        style: FontStyle::Normal,
                    },
                    color: self.theme.muted_marker,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if let Ok(mut lines) = window.text_system().shape_text(
                    SharedString::from(lang.clone()),
                    px(badge_size),
                    &[badge_run],
                    None,
                    None,
                ) {
                    if let Some(badge) = lines.drain(..).next() {
                        let badge_h = px(self.theme.line_height_for(badge_size));
                        let (top_pad, _) = self.vertical_padding();
                        let badge_w = badge.width();
                        let badge_x = bounds.right() - px(10.) - badge_w;
                        let text_end_x = data.text_origin.x + data.wrapped.width() + px(12.);
                        if badge_x > text_end_x {
                            let badge_y = bounds.origin.y
                                + px(top_pad)
                                + ((data.line_height - badge_h) * 0.5).max(px(0.));
                            let _ = badge.paint(
                                point(badge_x, badge_y),
                                badge_h,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                }
            }
        }

        // Quote vertical bars.
        if let LineKind::Quote { depth, .. } = self.proj.kind {
            for d in 0..depth {
                let x = bounds.origin.x + px((d as f32) * 14.0 + 3.0);
                window.paint_quad(fill(
                    Bounds::new(point(x, bounds.origin.y), size(px(2.), bounds.size.height)),
                    self.theme.quote_bar,
                ));
            }
        }

        // Horizontal rule when inactive.
        if matches!(self.proj.kind, LineKind::HorizontalRule) && !self.proj.revealed_line {
            let y = bounds.origin.y + data.line_height * 0.5;
            window.paint_quad(fill(
                Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(1.))),
                self.theme.hr,
            ));
        }

        // Heading bottom rule (H1 / H2).
        if self.theme.heading_rules
            && matches!(self.proj.kind, LineKind::Heading { level: 1 | 2, .. })
        {
            let y = bounds.bottom() - px(2.);
            window.paint_quad(fill(
                Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(1.))),
                self.theme.hr,
            ));
        }

        // Inline text backgrounds (inline code, highlight) drawn UNDER search & selection.
        if !self.proj.visual_text.is_empty() {
            let _ = data.wrapped.paint_background(
                data.text_origin,
                data.line_height,
                TextAlign::Left,
                Some(bounds),
                window,
                cx,
            );
        }

        // Search match highlight quads.
        for (idx, m) in self.search_matches.iter().enumerate() {
            if m.end <= self.proj.doc_range.start || m.start >= self.proj.doc_range.end {
                continue;
            }
            let color = if self.search_current == Some(idx) {
                self.theme.search_current
            } else {
                self.theme.search_match
            };
            paint_doc_range_quads(
                &self.proj,
                &data.wrapped,
                data.text_origin,
                data.line_height,
                bounds.size.width - px(data.indent_px),
                m,
                color,
                window,
            );
        }

        // Selection highlight quads.
        if !self.selection.is_empty()
            && self.selection.start <= self.proj.doc_range.end
            && self.selection.end >= self.proj.doc_range.start
        {
            paint_doc_range_quads(
                &self.proj,
                &data.wrapped,
                data.text_origin,
                data.line_height,
                bounds.size.width - px(data.indent_px),
                &self.selection,
                self.theme.selection,
                window,
            );
        }

        // Extra (multi-cursor / block visual) selection highlight quads.
        for extra in &self.extra_selections {
            if !extra.is_empty()
                && extra.start <= self.proj.doc_range.end
                && extra.end >= self.proj.doc_range.start
            {
                paint_doc_range_quads(
                    &self.proj,
                    &data.wrapped,
                    data.text_origin,
                    data.line_height,
                    bounds.size.width - px(data.indent_px),
                    extra,
                    self.theme.selection,
                    window,
                );
            }
        }

        // Text glyphs on top of selection highlights.
        if !self.proj.visual_text.is_empty() {
            let _ = data.wrapped.paint(
                data.text_origin,
                data.line_height,
                TextAlign::Left,
                Some(bounds),
                window,
                cx,
            );
        }

        // IME marked text underline.
        if let Some(marked) = &self.marked {
            if marked.start <= self.proj.doc_range.end && marked.end >= self.proj.doc_range.start {
                let s = marked.start.max(self.proj.doc_range.start);
                let e = marked.end.min(self.proj.doc_range.end);
                let vs = self.proj.doc_to_visual(s, Bias::Left);
                let ve = self.proj.doc_to_visual(e, Bias::Right);
                if let (Some(p1), Some(p2)) = (
                    data.wrapped.position_for_index(vs, data.line_height),
                    data.wrapped.position_for_index(ve, data.line_height),
                ) {
                    if (p1.y - p2.y).abs() < px(1.) && p2.x > p1.x {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(
                                    data.text_origin.x + p1.x,
                                    data.text_origin.y + p1.y + data.line_height - px(2.),
                                ),
                                size(p2.x - p1.x, px(1.5)),
                            ),
                            self.theme.accent,
                        ));
                    }
                }
            }
        }

        // Caret (drawn when focused and selection is collapsed, or always in block-cursor mode).
        let show_caret = self.focused && (self.selection.is_empty() || self.theme.block_cursor);
        if show_caret {
            let caret_doc = self.caret_override.unwrap_or(if self.selection_reversed {
                self.selection.start
            } else {
                self.selection.end
            });
            if caret_doc >= self.proj.doc_range.start && caret_doc <= self.proj.doc_range.end {
                let vis = if self.proj.visual_text.is_empty() {
                    0
                } else {
                    self.proj.doc_to_visual(caret_doc, Bias::Right)
                };
                if let Some(pos) = data.wrapped.position_for_index(vis, data.line_height) {
                    let caret_w = if self.theme.block_cursor {
                        let fallback = px((data.font_size * 0.6).max(6.));
                        let vis_next = if vis < self.proj.visual_text.len() {
                            let mut next = vis + 1;
                            while next < self.proj.visual_text.len()
                                && !self.proj.visual_text.is_char_boundary(next)
                            {
                                next += 1;
                            }
                            next
                        } else {
                            vis
                        };
                        if vis_next > vis {
                            data.wrapped
                                .position_for_index(vis_next, data.line_height)
                                .and_then(|p_next| {
                                    if (p_next.y - pos.y).abs() < px(1.)
                                        && p_next.x - pos.x > px(1.)
                                    {
                                        Some(p_next.x - pos.x)
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(fallback)
                        } else {
                            fallback
                        }
                    } else {
                        px(2.)
                    };
                    let color = if self.theme.block_cursor {
                        self.theme.caret.opacity(0.75)
                    } else {
                        self.theme.caret
                    };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(data.text_origin.x + pos.x, data.text_origin.y + pos.y),
                            size(caret_w, data.line_height),
                        ),
                        color,
                    ));
                }
            }
        }

        let _ = data.checkbox_hit;
    }
}

fn paint_doc_range_quads(
    proj: &LineProjection,
    wrapped: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    row_width: Pixels,
    doc_range: &Range<usize>,
    color: gpui_kit::Hsla,
    window: &mut Window,
) {
    let clamped_start = doc_range.start.max(proj.doc_range.start);
    let clamped_end = doc_range.end.min(proj.doc_range.end);
    let vis_start = if proj.visual_text.is_empty() {
        0
    } else {
        proj.doc_to_visual(clamped_start, Bias::Left)
    };
    let vis_end = if proj.visual_text.is_empty() {
        0
    } else {
        proj.doc_to_visual(clamped_end, Bias::Right)
    };
    let (Some(p_start), Some(p_end)) = (
        wrapped.position_for_index(vis_start, line_height),
        wrapped.position_for_index(vis_end, line_height),
    ) else {
        return;
    };

    if (p_start.y - p_end.y).abs() < px(1.) {
        let extends_past_line = doc_range.end > proj.doc_range.end;
        let w = if extends_past_line {
            let base = (p_end.x - p_start.x).max(px(0.));
            (base + px(8.)).min((row_width - p_start.x).max(px(8.)))
        } else {
            (p_end.x - p_start.x).max(px(0.))
        };
        if w > px(0.) {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + p_start.x, origin.y + p_start.y),
                    size(w, line_height),
                ),
                color,
            ));
        }
    } else {
        // Multi-row wrapped selection on this logical line.
        let mut y = p_start.y;
        let first_w = (row_width - p_start.x).max(px(0.));
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + p_start.x, origin.y + y),
                size(first_w, line_height),
            ),
            color,
        ));
        y += line_height;
        while y + px(1.) < p_end.y {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y + y),
                    size(row_width.max(px(0.)), line_height),
                ),
                color,
            ));
            y += line_height;
        }
        if p_end.x > px(0.) {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y + p_end.y),
                    size(p_end.x, line_height),
                ),
                color,
            ));
        }
    }
}
