//! Live-preview projection from raw document syntax to styled visual lines.
//!
//! Produces a bidirectional `doc_byte <-> visual_byte` map (`MapSegment`) so the
//! canonical UTF-8 buffer remains the single source of truth while markers are
//! cleanly hidden, replaced, or dimmed on demand.

use std::ops::Range;

use crate::buffer::TextBuffer;
use crate::syntax::{CalloutKind, DocumentSyntax, InlineSpan, LineKind};

/// Bias used when mapping a document byte offset to a visual position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bias {
    Left,
    Right,
}

/// Strategy controlling when Markdown syntax markers become visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RevealPolicy {
    /// Obsidian-style: inline markers reveal only when cursor/selection touches
    /// that specific span; line prefixes reveal on the active line.
    #[default]
    PerSpan,
    /// Reveals every marker and link/wikilink/highlight syntax on the active line.
    PerLine,
    /// Source mode: nothing is hidden; syntax markers are styled dimmed.
    AlwaysRaw,
}

/// Inputs that influence how a line is projected on a given frame.
#[derive(Clone, Copy, Debug)]
pub struct ProjectionContext<'a> {
    pub selection: &'a Range<usize>,
    /// Read-until-focus: when `false`, even line 0 renders cleanly.
    pub focused_ever: bool,
    /// IME composition guard: keep the active line revealed while composing.
    pub composing: bool,
    /// Search match byte ranges: spans touched by a match reveal hidden syntax.
    pub search_matches: &'a [Range<usize>],
    pub policy: RevealPolicy,
    /// Keep `#` heading markers visible in `muted_marker` color (Tuff Mono style).
    pub heading_marks: bool,
    /// Render task checkboxes as `[ ]` / `[x]` text instead of atom glyph boxes.
    pub mono_task_markers: bool,
    /// True when the host renders standalone image embeds as widgets beneath the line.
    pub has_image_widget: bool,
    /// True when the host renders display math blocks (`$$...$$`) as widgets.
    pub has_math_widget: bool,
    /// True when the host renders this fenced code block's language as a widget.
    pub code_fence_is_widget: bool,
    /// Optional label lookup for callouts without a custom title (`None` = English uppercase defaults).
    pub callout_labels: Option<fn(CalloutKind) -> &'static str>,
}

/// Visual styling flags for a projected span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    pub highlight: bool,
    pub muted_marker: bool,
    pub heading: Option<u8>,
    pub callout_accent: Option<CalloutKind>,
}

/// A styled UTF-8 range inside `LineProjection::visual_text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSpan {
    pub visual: Range<usize>,
    pub style: SpanStyle,
}

/// Kind of atomic replacement token rendered inline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtomKind {
    Checkbox { checked: bool },
    Bullet,
    CalloutTag { kind: CalloutKind },
}

/// Mapping segment tying raw document bytes to projected visual bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapSegment {
    /// 1:1 identical UTF-8 bytes in document and visual string.
    Visible {
        doc: Range<usize>,
        visual: Range<usize>,
    },
    /// Hidden raw syntax (zero width in visual text).
    Hidden {
        doc: Range<usize>,
        visual_pos: usize,
    },
    /// Atomic visual glyph replacing raw document bytes (e.g. `• `, `☐ `, `☑ `).
    Atom {
        doc: Range<usize>,
        visual: Range<usize>,
        kind: AtomKind,
    },
}

/// Framing metadata for a visible line belonging to a fenced code block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlockEdge {
    pub is_first_visible: bool,
    pub is_last_visible: bool,
    /// Optional language badge shown top-right when opening/closing fences are collapsed.
    pub lang_badge: Option<String>,
}

/// Clickable link or wikilink mapped to both document and visual byte ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkTarget {
    pub doc: Range<usize>,
    pub visual: Range<usize>,
    pub url: String,
    pub is_wikilink: bool,
}

/// Framing metadata for a line belonging to an Obsidian-style callout block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalloutEdge {
    pub kind: CalloutKind,
    pub is_first: bool,
    pub is_last: bool,
    pub is_header: bool,
}

/// Projected representation of a single logical line.
#[derive(Clone, Debug)]
pub struct LineProjection {
    pub line_index: usize,
    pub doc_range: Range<usize>,
    pub kind: LineKind,
    pub revealed_line: bool,
    pub visual_text: String,
    pub styled_spans: Vec<StyledSpan>,
    pub segments: Vec<MapSegment>,
    /// Document byte offset of `[` inside a task item checkbox (`- [ ]`).
    pub checkbox_doc_offset: Option<usize>,
    /// Visual ranges of rendered links mapped to their target URL.
    pub link_ranges: Vec<(Range<usize>, String)>,
    /// Full link/wikilink hit-test metadata for Ctrl/Cmd-click navigation.
    pub link_targets: Vec<LinkTarget>,
    /// True when a closed code fence, math block, SVG block, or standalone image line should collapse while inactive.
    pub hide_entire_line: bool,
    /// Framing metadata for fenced code block lines.
    pub code_block: Option<CodeBlockEdge>,
    /// Framing metadata for Obsidian callout lines.
    pub callout: Option<CalloutEdge>,
}

#[derive(Clone, Debug)]
enum Replacement {
    Hidden,
    Dimmed,
    Atom { text: String, kind: AtomKind },
}

#[derive(Clone, Debug)]
struct RangeEdit {
    doc: Range<usize>,
    repl: Replacement,
}

/// Project a single logical line using the given syntax and reveal context.
pub fn project_line(
    buffer: &TextBuffer,
    syntax: &DocumentSyntax,
    line_ix: usize,
    ctx: &ProjectionContext<'_>,
) -> LineProjection {
    let line_syn = &syntax.lines[line_ix];
    let doc_range = line_syn.doc_range.clone();
    let line_text = &buffer.as_str()[doc_range.clone()];

    let active_line = ctx.focused_ever && line_intersects_selection(&doc_range, ctx.selection);
    let revealed_line =
        ctx.policy == RevealPolicy::AlwaysRaw || active_line || (ctx.composing && active_line);

    let mut hide_entire_line = false;
    let mut code_block: Option<CodeBlockEdge> = None;
    let mut callout: Option<CalloutEdge> = None;
    let mut edits: Vec<RangeEdit> = Vec::new();
    let mut base_style = SpanStyle::default();
    let mut checkbox_doc_offset: Option<usize> = None;
    let mut style_ops: Vec<(Range<usize>, SpanStyle)> = Vec::new();
    let mut link_doc_ranges: Vec<(Range<usize>, String, bool)> = Vec::new();

    // Block / line prefix handling.
    match &line_syn.kind {
        LineKind::Heading { level, prefix } => {
            base_style.heading = Some(*level);
            base_style.bold = true;
            if ctx.policy == RevealPolicy::AlwaysRaw || revealed_line || ctx.heading_marks {
                edits.push(RangeEdit {
                    doc: prefix.clone(),
                    repl: Replacement::Dimmed,
                });
            } else {
                edits.push(RangeEdit {
                    doc: prefix.clone(),
                    repl: Replacement::Hidden,
                });
            }
        }
        LineKind::Quote { prefix, .. } => {
            edits.push(RangeEdit {
                doc: prefix.clone(),
                repl: if revealed_line {
                    Replacement::Dimmed
                } else {
                    Replacement::Hidden
                },
            });
        }
        LineKind::ListItem {
            marker, ordered, ..
        } => {
            if !ordered {
                edits.push(RangeEdit {
                    doc: marker.clone(),
                    repl: if revealed_line {
                        Replacement::Dimmed
                    } else {
                        Replacement::Atom {
                            text: "• ".to_owned(),
                            kind: AtomKind::Bullet,
                        }
                    },
                });
            } else {
                edits.push(RangeEdit {
                    doc: marker.clone(),
                    repl: Replacement::Dimmed,
                });
            }
        }
        LineKind::TaskItem {
            list_marker,
            checkbox,
            checked,
            ..
        } => {
            checkbox_doc_offset = Some(checkbox.start);
            if revealed_line {
                edits.push(RangeEdit {
                    doc: list_marker.clone(),
                    repl: Replacement::Dimmed,
                });
                edits.push(RangeEdit {
                    doc: checkbox.clone(),
                    repl: Replacement::Dimmed,
                });
            } else {
                // Hide `- ` so we never draw `• ☐` side by side.
                edits.push(RangeEdit {
                    doc: list_marker.clone(),
                    repl: Replacement::Hidden,
                });
                if ctx.mono_task_markers {
                    edits.push(RangeEdit {
                        doc: checkbox.clone(),
                        repl: Replacement::Dimmed,
                    });
                } else {
                    edits.push(RangeEdit {
                        doc: checkbox.clone(),
                        repl: Replacement::Atom {
                            text: if *checked {
                                "☑".to_owned()
                            } else {
                                "☐".to_owned()
                            },
                            kind: AtomKind::Checkbox { checked: *checked },
                        },
                    });
                }
            }
        }
        LineKind::HorizontalRule => {
            if revealed_line {
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Dimmed,
                });
            } else {
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            }
        }
        LineKind::CodeFence { block_lines, .. } => {
            let (closed, lang) = code_block_info(buffer, syntax, block_lines);
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits_fence =
                code_block_fence_hit(syntax, block_lines, closed, ctx.search_matches);
            let widget_collapsed = closed
                && ctx.code_fence_is_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_fence;
            let fences_collapsed = closed
                && block_lines.len() > 2
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_fence;
            base_style.code = true;
            if widget_collapsed || fences_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                let _ = lang;
                code_block = Some(CodeBlockEdge {
                    is_first_visible: line_ix == block_lines.start,
                    is_last_visible: line_ix + 1 == block_lines.end,
                    lang_badge: None,
                });
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Dimmed,
                });
            }
        }
        LineKind::CodeLine { block_lines } => {
            let (closed, lang) = code_block_info(buffer, syntax, block_lines);
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits_fence =
                code_block_fence_hit(syntax, block_lines, closed, ctx.search_matches);
            let widget_collapsed = closed
                && ctx.code_fence_is_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_fence;
            base_style.code = true;
            if widget_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                let fences_collapsed = closed
                    && block_lines.len() > 2
                    && ctx.policy != RevealPolicy::AlwaysRaw
                    && !block_active
                    && !search_hits_fence;
                let first_vis = if fences_collapsed {
                    block_lines.start + 1
                } else {
                    block_lines.start
                };
                let last_vis = if fences_collapsed {
                    block_lines.end - 2
                } else {
                    block_lines.end - 1
                };
                let is_first_visible = line_ix == first_vis;
                let is_last_visible = line_ix == last_vis;
                code_block = Some(CodeBlockEdge {
                    is_first_visible,
                    is_last_visible,
                    lang_badge: if fences_collapsed && is_first_visible {
                        lang
                    } else {
                        None
                    },
                });
            }
        }
        LineKind::MathFence {
            block_lines,
            closed,
            ..
        } => {
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits_block = block_match_hit(syntax, block_lines, ctx.search_matches);
            let widget_collapsed = *closed
                && ctx.has_math_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_block;
            let fences_collapsed = *closed
                && block_lines.len() > 2
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_block;
            base_style.code = true;
            if widget_collapsed || fences_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                code_block = Some(CodeBlockEdge {
                    is_first_visible: line_ix == block_lines.start,
                    is_last_visible: line_ix + 1 == block_lines.end,
                    lang_badge: None,
                });
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Dimmed,
                });
            }
        }
        LineKind::MathLine { block_lines } => {
            let closed = matches!(
                syntax.lines.get(block_lines.start).map(|l| &l.kind),
                Some(LineKind::MathFence { closed: true, .. })
            );
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits_block = block_match_hit(syntax, block_lines, ctx.search_matches);
            let widget_collapsed = closed
                && ctx.has_math_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits_block;
            base_style.code = true;
            if widget_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                let fences_collapsed = closed
                    && block_lines.len() > 2
                    && ctx.policy != RevealPolicy::AlwaysRaw
                    && !block_active
                    && !search_hits_block;
                let first_vis = if fences_collapsed {
                    block_lines.start + 1
                } else {
                    block_lines.start
                };
                let last_vis = if fences_collapsed {
                    block_lines.end - 2
                } else {
                    block_lines.end - 1
                };
                let is_first_visible = line_ix == first_vis;
                let is_last_visible = line_ix == last_vis;
                code_block = Some(CodeBlockEdge {
                    is_first_visible,
                    is_last_visible,
                    lang_badge: if fences_collapsed && is_first_visible {
                        Some("math".to_owned())
                    } else {
                        None
                    },
                });
            }
        }
        LineKind::MathSingleLine { .. } => {
            let search_hits_line = any_match_intersects(ctx.search_matches, &doc_range);
            let widget_collapsed = ctx.has_math_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !revealed_line
                && !search_hits_line;
            base_style.code = true;
            if widget_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                code_block = Some(CodeBlockEdge {
                    is_first_visible: true,
                    is_last_visible: true,
                    lang_badge: Some("tex".to_owned()),
                });
            }
        }
        LineKind::TableRow {
            block_lines,
            row_index,
            ..
        } => {
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits_table = block_match_hit(syntax, block_lines, ctx.search_matches);
            let collapsed =
                ctx.policy != RevealPolicy::AlwaysRaw && !block_active && !search_hits_table;
            if collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                base_style.code = true;
                code_block = Some(CodeBlockEdge {
                    is_first_visible: *row_index == 0,
                    is_last_visible: line_ix + 1 == block_lines.end,
                    lang_badge: None,
                });
                if *row_index == 1 {
                    edits.push(RangeEdit {
                        doc: doc_range.clone(),
                        repl: Replacement::Dimmed,
                    });
                } else {
                    for pipe in table_pipe_ranges(line_text, doc_range.start) {
                        edits.push(RangeEdit {
                            doc: pipe,
                            repl: Replacement::Dimmed,
                        });
                    }
                }
            }
        }
        LineKind::CalloutHeader {
            kind,
            prefix,
            tag,
            title,
            block_lines,
        } => {
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits = block_match_hit(syntax, block_lines, ctx.search_matches);
            let revealed = ctx.policy == RevealPolicy::AlwaysRaw || block_active || search_hits;
            callout = Some(CalloutEdge {
                kind: *kind,
                is_first: true,
                is_last: line_ix + 1 == block_lines.end,
                is_header: true,
            });
            if revealed {
                edits.push(RangeEdit {
                    doc: prefix.clone(),
                    repl: Replacement::Dimmed,
                });
                edits.push(RangeEdit {
                    doc: tag.clone(),
                    repl: Replacement::Dimmed,
                });
            } else {
                edits.push(RangeEdit {
                    doc: prefix.clone(),
                    repl: Replacement::Hidden,
                });
                if title.is_some() {
                    edits.push(RangeEdit {
                        doc: tag.clone(),
                        repl: Replacement::Hidden,
                    });
                } else {
                    let label = ctx
                        .callout_labels
                        .map_or_else(|| kind.default_title(), |f| f(*kind));
                    edits.push(RangeEdit {
                        doc: tag.clone(),
                        repl: Replacement::Atom {
                            text: label.to_owned(),
                            kind: AtomKind::CalloutTag { kind: *kind },
                        },
                    });
                }
                base_style.bold = true;
                base_style.callout_accent = Some(*kind);
            }
        }
        LineKind::CalloutBody {
            kind,
            prefix,
            block_lines,
        } => {
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits = block_match_hit(syntax, block_lines, ctx.search_matches);
            let revealed = ctx.policy == RevealPolicy::AlwaysRaw || block_active || search_hits;
            callout = Some(CalloutEdge {
                kind: *kind,
                is_first: false,
                is_last: line_ix + 1 == block_lines.end,
                is_header: false,
            });
            edits.push(RangeEdit {
                doc: prefix.clone(),
                repl: if revealed {
                    Replacement::Dimmed
                } else {
                    Replacement::Hidden
                },
            });
        }
        LineKind::HtmlSvg {
            block_lines,
            closed,
        } => {
            let block_active =
                ctx.focused_ever && block_intersects_selection(syntax, block_lines, ctx.selection);
            let search_hits = block_match_hit(syntax, block_lines, ctx.search_matches);
            let widget_collapsed = *closed
                && ctx.has_image_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !block_active
                && !search_hits;
            base_style.code = true;
            if widget_collapsed {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            } else {
                code_block = Some(CodeBlockEdge {
                    is_first_visible: line_ix == block_lines.start,
                    is_last_visible: line_ix + 1 == block_lines.end,
                    lang_badge: if line_ix == block_lines.start {
                        Some("svg".to_owned())
                    } else {
                        None
                    },
                });
            }
        }
        LineKind::Body => {
            if ctx.has_image_widget
                && ctx.policy != RevealPolicy::AlwaysRaw
                && !revealed_line
                && !any_match_intersects(ctx.search_matches, &doc_range)
                && is_standalone_image_line(buffer, &doc_range, &line_syn.inlines)
            {
                hide_entire_line = true;
                edits.push(RangeEdit {
                    doc: doc_range.clone(),
                    repl: Replacement::Hidden,
                });
            }
        }
    }

    // Inline marker handling.
    if hide_entire_line {
        // Entire line is hidden behind a block widget; skip redundant inline edits.
    } else {
        for span in &line_syn.inlines {
            let reveal_span = should_reveal_span(span, active_line, ctx);
            let marker_repl = if reveal_span {
                Replacement::Dimmed
            } else {
                Replacement::Hidden
            };

            match span {
                InlineSpan::BoldItalic {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            bold: true,
                            italic: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Bold {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            bold: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Italic {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            italic: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Strike {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            strike: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Code {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            code: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Highlight {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            highlight: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Link {
                    open_bracket,
                    label,
                    close_to_end,
                    url,
                    ..
                } => {
                    let target_url = buffer.slice(url.clone()).to_owned();
                    link_doc_ranges.push((label.clone(), target_url, false));
                    edits.push(RangeEdit {
                        doc: open_bracket.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        label.clone(),
                        SpanStyle {
                            link: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close_to_end.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::WikiLink {
                    open,
                    target,
                    alias,
                    close,
                    ..
                } => {
                    let target_url = buffer.slice(target.clone()).to_owned();
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    if let Some(alias_range) = alias {
                        let hide_target_pipe = target.start..alias_range.start;
                        edits.push(RangeEdit {
                            doc: hide_target_pipe,
                            repl: marker_repl.clone(),
                        });
                        link_doc_ranges.push((alias_range.clone(), target_url, true));
                        style_ops.push((
                            alias_range.clone(),
                            SpanStyle {
                                link: true,
                                ..base_style
                            },
                        ));
                    } else {
                        link_doc_ranges.push((target.clone(), target_url, true));
                        style_ops.push((
                            target.clone(),
                            SpanStyle {
                                link: true,
                                ..base_style
                            },
                        ));
                    }
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Image { full, url, .. } => {
                    // Raw markdown source stays visible/dimmed when the line is active or has no image widget.
                    let target_url = buffer.slice(url.clone()).to_owned();
                    link_doc_ranges.push((full.clone(), target_url, false));
                    edits.push(RangeEdit {
                        doc: full.clone(),
                        repl: Replacement::Dimmed,
                    });
                }
                InlineSpan::Escape { slash, .. } => {
                    edits.push(RangeEdit {
                        doc: slash.clone(),
                        repl: marker_repl,
                    });
                }
                InlineSpan::Math {
                    open,
                    content,
                    close,
                    ..
                } => {
                    edits.push(RangeEdit {
                        doc: open.clone(),
                        repl: marker_repl.clone(),
                    });
                    style_ops.push((
                        content.clone(),
                        SpanStyle {
                            italic: true,
                            code: true,
                            ..base_style
                        },
                    ));
                    edits.push(RangeEdit {
                        doc: close.clone(),
                        repl: marker_repl,
                    });
                }
            }
        }
    }

    edits.sort_by_key(|e| (e.doc.start, e.doc.end));

    // Build visual_text, segments, and styled_spans in one forward pass.
    let mut visual_text = String::with_capacity(line_text.len());
    let mut segments = Vec::with_capacity(edits.len() * 2 + 1);
    let mut styled_spans: Vec<StyledSpan> = Vec::with_capacity(edits.len() * 2 + 1);

    let mut cursor_doc = doc_range.start;
    let mut edit_idx = 0;

    while cursor_doc < doc_range.end {
        while edit_idx < edits.len() && edits[edit_idx].doc.end <= cursor_doc {
            edit_idx += 1;
        }
        let next_edit = edits.get(edit_idx);
        let seg_end = next_edit
            .map(|e| e.doc.start.clamp(cursor_doc, doc_range.end))
            .unwrap_or(doc_range.end);

        if seg_end > cursor_doc {
            push_visible_chunk(
                buffer.as_str(),
                cursor_doc..seg_end,
                base_style,
                &style_ops,
                &mut visual_text,
                &mut segments,
                &mut styled_spans,
            );
            cursor_doc = seg_end;
            continue;
        }

        if let Some(edit) = next_edit {
            let e_start = edit.doc.start.max(cursor_doc);
            let e_end = edit.doc.end.min(doc_range.end);
            if e_end <= e_start {
                edit_idx += 1;
                continue;
            }
            match &edit.repl {
                Replacement::Hidden => {
                    segments.push(MapSegment::Hidden {
                        doc: e_start..e_end,
                        visual_pos: visual_text.len(),
                    });
                }
                Replacement::Dimmed => {
                    let vis_start = visual_text.len();
                    visual_text.push_str(&buffer.as_str()[e_start..e_end]);
                    let vis_end = visual_text.len();
                    segments.push(MapSegment::Visible {
                        doc: e_start..e_end,
                        visual: vis_start..vis_end,
                    });
                    push_styled_span(
                        &mut styled_spans,
                        vis_start..vis_end,
                        SpanStyle {
                            muted_marker: true,
                            ..base_style
                        },
                    );
                }
                Replacement::Atom { text, kind } => {
                    let vis_start = visual_text.len();
                    visual_text.push_str(text);
                    let vis_end = visual_text.len();
                    segments.push(MapSegment::Atom {
                        doc: e_start..e_end,
                        visual: vis_start..vis_end,
                        kind: *kind,
                    });
                    push_styled_span(
                        &mut styled_spans,
                        vis_start..vis_end,
                        SpanStyle {
                            muted_marker: matches!(kind, AtomKind::Bullet),
                            bold: matches!(kind, AtomKind::CalloutTag { .. }) || base_style.bold,
                            callout_accent: match kind {
                                AtomKind::CalloutTag { kind } => Some(*kind),
                                _ => base_style.callout_accent,
                            },
                            ..base_style
                        },
                    );
                }
            }
            cursor_doc = e_end;
            edit_idx += 1;
        }
    }

    let mut link_ranges = Vec::with_capacity(link_doc_ranges.len());
    let mut link_targets = Vec::with_capacity(link_doc_ranges.len());
    for (doc_r, url, is_wikilink) in link_doc_ranges {
        let vis_start = map_doc_to_visual(&segments, doc_range.start, doc_r.start, Bias::Left);
        let vis_end = map_doc_to_visual(&segments, doc_range.start, doc_r.end, Bias::Right);
        if vis_end > vis_start {
            link_ranges.push((vis_start..vis_end, url.clone()));
            link_targets.push(LinkTarget {
                doc: doc_r,
                visual: vis_start..vis_end,
                url,
                is_wikilink,
            });
        }
    }

    LineProjection {
        line_index: line_ix,
        doc_range,
        kind: line_syn.kind.clone(),
        revealed_line,
        visual_text,
        styled_spans,
        segments,
        checkbox_doc_offset,
        link_ranges,
        link_targets,
        hide_entire_line,
        code_block,
        callout,
    }
}

fn looks_like_image_filename(target: &str) -> bool {
    let target = target.split('#').next().unwrap_or(target).trim();
    let Some((_, ext)) = target.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tif" | "tiff" | "ico"
    )
}

fn is_standalone_image_line(
    buffer: &TextBuffer,
    doc_range: &Range<usize>,
    inlines: &[InlineSpan],
) -> bool {
    if inlines.len() != 1 {
        return false;
    }
    let InlineSpan::Image {
        full,
        url,
        is_wikilink,
        ..
    } = &inlines[0]
    else {
        return false;
    };
    if *is_wikilink && !looks_like_image_filename(buffer.slice(url.clone())) {
        return false;
    }
    let before = buffer.slice(doc_range.start..full.start);
    let after = buffer.slice(full.end..doc_range.end);
    before.trim().is_empty() && after.trim().is_empty()
}

fn block_match_hit(
    syntax: &DocumentSyntax,
    block_lines: &Range<usize>,
    matches: &[Range<usize>],
) -> bool {
    if matches.is_empty() || block_lines.is_empty() {
        return false;
    }
    let start = syntax.lines[block_lines.start].doc_range.start;
    let end = syntax.lines[block_lines.end - 1].doc_range.end;
    any_match_intersects(matches, &(start..end))
}

fn table_pipe_ranges(line: &str, base: usize) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut pipes = Vec::new();
    let mut i = 0usize;
    let mut in_ticks: Option<usize> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'`' {
            let mut run = 0usize;
            while i + run < bytes.len() && bytes[i + run] == b'`' {
                run += 1;
            }
            match in_ticks {
                None => in_ticks = Some(run),
                Some(open) if open == run => in_ticks = None,
                Some(_) => {}
            }
            i += run;
            continue;
        }
        if in_ticks.is_none() && b == b'|' {
            pipes.push((base + i)..(base + i + 1));
        }
        i += 1;
    }
    pipes
}

fn code_block_info(
    buffer: &TextBuffer,
    syntax: &DocumentSyntax,
    block_lines: &Range<usize>,
) -> (bool, Option<String>) {
    match syntax.lines.get(block_lines.start).map(|l| &l.kind) {
        Some(LineKind::CodeFence { closed, info, .. }) => {
            let lang = info
                .as_ref()
                .map(|r| buffer.slice(r.clone()).trim().to_owned())
                .filter(|s| !s.is_empty());
            (*closed, lang)
        }
        _ => (false, None),
    }
}

fn code_block_fence_hit(
    syntax: &DocumentSyntax,
    block_lines: &Range<usize>,
    closed: bool,
    matches: &[Range<usize>],
) -> bool {
    if matches.is_empty() || block_lines.is_empty() {
        return false;
    }
    if let Some(open) = syntax.lines.get(block_lines.start) {
        if any_match_intersects(matches, &open.doc_range) {
            return true;
        }
    }
    if closed && block_lines.len() >= 2 {
        if let Some(close) = syntax.lines.get(block_lines.end - 1) {
            if any_match_intersects(matches, &close.doc_range) {
                return true;
            }
        }
    }
    false
}

fn push_visible_chunk(
    full_text: &str,
    range: Range<usize>,
    base_style: SpanStyle,
    style_ops: &[(Range<usize>, SpanStyle)],
    visual_text: &mut String,
    segments: &mut Vec<MapSegment>,
    styled_spans: &mut Vec<StyledSpan>,
) {
    let vis_start = visual_text.len();
    visual_text.push_str(&full_text[range.clone()]);
    let vis_end = visual_text.len();
    segments.push(MapSegment::Visible {
        doc: range.clone(),
        visual: vis_start..vis_end,
    });

    // Split the visible chunk by any active style_ops covering sub-ranges.
    let mut cuts = Vec::new();
    cuts.push(range.start);
    cuts.push(range.end);
    for (op_range, _) in style_ops {
        if op_range.end > range.start && op_range.start < range.end {
            cuts.push(op_range.start.max(range.start));
            cuts.push(op_range.end.min(range.end));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();

    for win in cuts.windows(2) {
        let s = win[0];
        let e = win[1];
        if e <= s {
            continue;
        }
        let mut style = base_style;
        for (op_range, op_style) in style_ops {
            if op_range.start <= s && op_range.end >= e {
                style.bold |= op_style.bold;
                style.italic |= op_style.italic;
                style.strike |= op_style.strike;
                style.code |= op_style.code;
                style.link |= op_style.link;
                style.highlight |= op_style.highlight;
            }
        }
        let rel_s = vis_start + (s - range.start);
        let rel_e = vis_start + (e - range.start);
        push_styled_span(styled_spans, rel_s..rel_e, style);
    }
}

fn push_styled_span(spans: &mut Vec<StyledSpan>, visual: Range<usize>, style: SpanStyle) {
    if visual.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.visual.end == visual.start && last.style == style {
            last.visual.end = visual.end;
            return;
        }
    }
    spans.push(StyledSpan { visual, style });
}

fn should_reveal_span(span: &InlineSpan, active_line: bool, ctx: &ProjectionContext<'_>) -> bool {
    if ctx.policy == RevealPolicy::AlwaysRaw {
        return true;
    }
    if !ctx.focused_ever {
        return false;
    }
    let full = span.full_range();
    if any_match_intersects(ctx.search_matches, full) {
        return true;
    }
    let touched = selection_touches_range(ctx.selection, full);
    match ctx.policy {
        RevealPolicy::AlwaysRaw => true,
        RevealPolicy::PerSpan => touched,
        RevealPolicy::PerLine => active_line,
    }
}

/// True if the selection caret or range lies on this line (inclusive of line end).
pub fn line_intersects_selection(doc_range: &Range<usize>, selection: &Range<usize>) -> bool {
    if selection.is_empty() {
        selection.start >= doc_range.start && selection.start <= doc_range.end
    } else {
        selection.start <= doc_range.end && selection.end >= doc_range.start
    }
}

/// True if the selection touches or overlaps any line of a fenced code block.
pub fn block_intersects_selection(
    syntax: &DocumentSyntax,
    block_lines: &Range<usize>,
    selection: &Range<usize>,
) -> bool {
    if block_lines.is_empty() {
        return false;
    }
    let start = syntax.lines[block_lines.start].doc_range.start;
    let end = syntax.lines[block_lines.end - 1].doc_range.end;
    line_intersects_selection(&(start..end), selection)
}

/// True if the selection caret or range touches `span` (inclusive endpoints).
pub fn selection_touches_range(selection: &Range<usize>, span: &Range<usize>) -> bool {
    if selection.is_empty() {
        selection.start >= span.start && selection.start <= span.end
    } else {
        selection.start <= span.end && selection.end >= span.start
    }
}

fn any_match_intersects(matches: &[Range<usize>], span: &Range<usize>) -> bool {
    matches
        .iter()
        .any(|m| !m.is_empty() && m.start < span.end && m.end > span.start)
}

fn map_doc_to_visual(
    segments: &[MapSegment],
    line_start: usize,
    doc_byte: usize,
    bias: Bias,
) -> usize {
    if doc_byte <= line_start {
        return 0;
    }
    for seg in segments {
        match seg {
            MapSegment::Visible { doc, visual } => {
                if doc_byte >= doc.start && doc_byte <= doc.end {
                    return visual.start + (doc_byte - doc.start);
                }
            }
            MapSegment::Hidden { doc, visual_pos } => {
                if doc_byte >= doc.start && doc_byte <= doc.end {
                    return *visual_pos;
                }
            }
            MapSegment::Atom { doc, visual, .. } => {
                if doc_byte >= doc.start && doc_byte <= doc.end {
                    return match bias {
                        Bias::Left => visual.start,
                        Bias::Right => visual.end,
                    };
                }
            }
        }
    }
    segments
        .last()
        .map(|s| match s {
            MapSegment::Visible { visual, .. } | MapSegment::Atom { visual, .. } => visual.end,
            MapSegment::Hidden { visual_pos, .. } => *visual_pos,
        })
        .unwrap_or(0)
}

impl LineProjection {
    /// Map a document byte offset on this line to a UTF-8 byte offset in `visual_text`.
    pub fn doc_to_visual(&self, doc_byte: usize, bias: Bias) -> usize {
        map_doc_to_visual(&self.segments, self.doc_range.start, doc_byte, bias)
            .min(self.visual_text.len())
    }

    /// Map a UTF-8 byte offset in `visual_text` back to a document byte offset.
    pub fn visual_to_doc(&self, visual_byte: usize) -> usize {
        let clamped = visual_byte.min(self.visual_text.len());
        for seg in &self.segments {
            match seg {
                MapSegment::Visible { doc, visual } => {
                    if clamped >= visual.start && clamped <= visual.end {
                        return doc.start + (clamped - visual.start);
                    }
                }
                MapSegment::Atom { doc, visual, .. } => {
                    if clamped >= visual.start && clamped <= visual.end {
                        let mid = visual.start + (visual.len() / 2);
                        return if clamped <= mid { doc.start } else { doc.end };
                    }
                }
                MapSegment::Hidden { .. } => {}
            }
        }
        self.doc_range.end
    }

    /// Step right to the next visible cursor stop (skipping consecutive `Hidden` and `Atom` interiors).
    pub fn next_visible_doc_pos(&self, doc_byte: usize, buffer: &TextBuffer) -> usize {
        let mut next = buffer.next_char_boundary(doc_byte).min(self.doc_range.end);
        loop {
            let mut jumped = false;
            for seg in &self.segments {
                match seg {
                    MapSegment::Hidden { doc, .. } | MapSegment::Atom { doc, .. } => {
                        if next > doc.start && next < doc.end {
                            next = doc.end.min(self.doc_range.end);
                            jumped = true;
                            break;
                        }
                    }
                    MapSegment::Visible { .. } => {}
                }
            }
            if !jumped {
                break;
            }
        }
        next
    }

    /// Step left to the previous visible cursor stop (skipping consecutive `Hidden` and `Atom` interiors).
    pub fn prev_visible_doc_pos(&self, doc_byte: usize, buffer: &TextBuffer) -> usize {
        let mut prev = buffer
            .prev_char_boundary(doc_byte)
            .max(self.doc_range.start);
        loop {
            let mut jumped = false;
            for seg in &self.segments {
                match seg {
                    MapSegment::Hidden { doc, .. } | MapSegment::Atom { doc, .. } => {
                        if prev > doc.start && prev < doc.end {
                            prev = doc.start.max(self.doc_range.start);
                            jumped = true;
                            break;
                        }
                    }
                    MapSegment::Visible { .. } => {}
                }
            }
            if !jumped {
                break;
            }
        }
        prev
    }
}
