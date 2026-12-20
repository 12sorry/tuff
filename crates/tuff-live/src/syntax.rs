//! Single-pass Markdown block and inline marker scanner with exact UTF-8 byte ranges.
//!
//! Pure Rust with no GPUI dependency so syntax rules can be fuzz- and unit-tested
//! independently of rendering.

use std::ops::Range;

use crate::buffer::TextBuffer;

/// Obsidian-style callout category parsed from `> [!TYPE]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Warning,
    Caution,
    Info,
    Important,
    Quote,
}

impl CalloutKind {
    /// Parse a callout tag name (case-insensitive).
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.to_ascii_lowercase().as_str() {
            "note" => Some(Self::Note),
            "tip" | "hint" => Some(Self::Tip),
            "warning" | "warn" => Some(Self::Warning),
            "caution" | "danger" | "error" | "bug" => Some(Self::Caution),
            "info" | "todo" => Some(Self::Info),
            "important" | "abstract" | "summary" => Some(Self::Important),
            "quote" | "cite" => Some(Self::Quote),
            _ => None,
        }
    }

    /// Default uppercase English label shown when the callout header has no custom title.
    pub fn default_title(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Warning => "WARNING",
            Self::Caution => "CAUTION",
            Self::Info => "INFO",
            Self::Important => "IMPORTANT",
            Self::Quote => "QUOTE",
        }
    }

    /// Default uppercase Russian label shown when the callout header has no custom title.
    pub fn default_title_ru(self) -> &'static str {
        match self {
            Self::Note => "ЗАМЕТКА",
            Self::Tip => "СОВЕТ",
            Self::Warning => "ПРЕДУПРЕЖДЕНИЕ",
            Self::Caution => "ОСТОРОЖНО",
            Self::Info => "ИНФО",
            Self::Important => "ВАЖНО",
            Self::Quote => "ЦИТАТА",
        }
    }
}

/// Column alignment for a GFM pipe table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

/// Structural classification of a single logical Markdown line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineKind {
    Body,
    Heading {
        level: u8,
        /// Byte range of `#...# ` (including trailing whitespace).
        prefix: Range<usize>,
    },
    Quote {
        depth: usize,
        /// Byte range of the quote prefix (supports `>`, `> >`, and `- > `).
        prefix: Range<usize>,
    },
    ListItem {
        indent: usize,
        /// Byte range of `- `, `* `, `+ `, `1. `, or `1) `.
        marker: Range<usize>,
        ordered: bool,
    },
    TaskItem {
        indent: usize,
        /// Byte range of the list marker preceding `[ ]` (e.g. `- `).
        list_marker: Range<usize>,
        /// Byte range of `[ ]` / `[x]` / `[X]`.
        checkbox: Range<usize>,
        /// Trailing space after `]` if present.
        checkbox_trailing: Range<usize>,
        checked: bool,
    },
    HorizontalRule,
    CodeFence {
        /// True only for an actual closing fence line (` ``` ` / `~~~`).
        is_closing: bool,
        info: Option<Range<usize>>,
        /// Logical line range (start..end exclusive) of the entire fenced block.
        block_lines: Range<usize>,
        /// Whether this fenced block has a matching closing fence.
        closed: bool,
    },
    CodeLine {
        /// Logical line range (start..end exclusive) of the entire fenced block.
        block_lines: Range<usize>,
    },
    MathFence {
        /// True only for an actual closing `$$` fence line.
        is_closing: bool,
        /// Logical line range (start..end exclusive) of the entire math block.
        block_lines: Range<usize>,
        /// Whether this math block has a matching closing `$$`.
        closed: bool,
    },
    MathLine {
        /// Logical line range (start..end exclusive) of the entire math block.
        block_lines: Range<usize>,
    },
    MathSingleLine {
        /// Inner TeX byte range between opening and closing `$$`.
        content: Range<usize>,
    },
    TableRow {
        /// Logical line range (start..end exclusive) of the entire GFM table.
        block_lines: Range<usize>,
        /// Zero-based row index inside the table (`0` = header, `1` = delimiter, `2+` = body).
        row_index: usize,
        /// Column alignments parsed from the delimiter row.
        alignments: Vec<TableAlign>,
    },
    CalloutHeader {
        kind: CalloutKind,
        /// Byte range of the quote prefix (`> `).
        prefix: Range<usize>,
        /// Byte range of `[!TYPE]` (plus optional `+`/`-` and trailing space before title).
        tag: Range<usize>,
        /// Optional custom title byte range on the header line.
        title: Option<Range<usize>>,
        /// Logical line range (start..end exclusive) of the entire callout.
        block_lines: Range<usize>,
    },
    CalloutBody {
        kind: CalloutKind,
        /// Byte range of the quote prefix (`> `).
        prefix: Range<usize>,
        /// Logical line range (start..end exclusive) of the entire callout.
        block_lines: Range<usize>,
    },
    HtmlSvg {
        /// Logical line range (start..end exclusive) of the `<svg>...</svg>` block.
        block_lines: Range<usize>,
        /// True when a matching `</svg>` closing tag was found.
        closed: bool,
    },
}

/// Inline Markdown span with exact document byte ranges for markers and content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    BoldItalic {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Bold {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Italic {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Strike {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Code {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Highlight {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
    Link {
        full: Range<usize>,
        open_bracket: Range<usize>,
        label: Range<usize>,
        close_to_end: Range<usize>,
        url: Range<usize>,
    },
    Image {
        full: Range<usize>,
        alt: Range<usize>,
        url: Range<usize>,
        is_wikilink: bool,
    },
    WikiLink {
        full: Range<usize>,
        open: Range<usize>,
        target: Range<usize>,
        alias: Option<Range<usize>>,
        close: Range<usize>,
    },
    Escape {
        full: Range<usize>,
        slash: Range<usize>,
    },
    Math {
        full: Range<usize>,
        open: Range<usize>,
        content: Range<usize>,
        close: Range<usize>,
    },
}

impl InlineSpan {
    /// Full document byte range of the span including opening and closing markers.
    pub fn full_range(&self) -> &Range<usize> {
        match self {
            InlineSpan::BoldItalic { full, .. }
            | InlineSpan::Bold { full, .. }
            | InlineSpan::Italic { full, .. }
            | InlineSpan::Strike { full, .. }
            | InlineSpan::Code { full, .. }
            | InlineSpan::Highlight { full, .. }
            | InlineSpan::Link { full, .. }
            | InlineSpan::Image { full, .. }
            | InlineSpan::WikiLink { full, .. }
            | InlineSpan::Escape { full, .. }
            | InlineSpan::Math { full, .. } => full,
        }
    }
}

/// Parsed syntax for one logical line.
#[derive(Clone, Debug)]
pub struct LineSyntax {
    pub doc_range: Range<usize>,
    pub kind: LineKind,
    pub inlines: Vec<InlineSpan>,
}

/// Full parsed syntax for a document.
#[derive(Clone, Debug, Default)]
pub struct DocumentSyntax {
    pub lines: Vec<LineSyntax>,
}

impl DocumentSyntax {
    /// Parse a full document buffer into per-line syntax and inline marker spans.
    pub fn parse(buffer: &TextBuffer) -> Self {
        let count = buffer.line_count();
        let mut lines: Vec<LineSyntax> = Vec::with_capacity(count);

        struct FenceState {
            start_line: usize,
            marker_byte: u8,
            marker_len: usize,
        }

        let mut fence: Option<FenceState> = None;
        let mut math_fence_start: Option<usize> = None;
        let mut svg_start: Option<usize> = None;

        for line_ix in 0..count {
            let doc_range = buffer.line_range(line_ix);
            let text = &buffer.as_str()[doc_range.clone()];

            if let Some(open) = &fence {
                if is_closing_fence(text, open.marker_byte, open.marker_len) {
                    let block_lines = open.start_line..(line_ix + 1);
                    for patch in &mut lines[open.start_line..line_ix] {
                        match &mut patch.kind {
                            LineKind::CodeFence {
                                block_lines: bl,
                                closed,
                                ..
                            } => {
                                *bl = block_lines.clone();
                                *closed = true;
                            }
                            LineKind::CodeLine { block_lines: bl } => {
                                *bl = block_lines.clone();
                            }
                            _ => {}
                        }
                    }
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::CodeFence {
                            is_closing: true,
                            info: None,
                            block_lines,
                            closed: true,
                        },
                        inlines: Vec::new(),
                    });
                    fence = None;
                } else {
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::CodeLine {
                            block_lines: open.start_line..(line_ix + 1),
                        },
                        inlines: Vec::new(),
                    });
                }
                continue;
            }

            if let Some(start_line) = math_fence_start {
                if text.trim() == "$$" {
                    let block_lines = start_line..(line_ix + 1);
                    for patch in &mut lines[start_line..line_ix] {
                        match &mut patch.kind {
                            LineKind::MathFence {
                                block_lines: bl,
                                closed,
                                ..
                            } => {
                                *bl = block_lines.clone();
                                *closed = true;
                            }
                            LineKind::MathLine { block_lines: bl } => {
                                *bl = block_lines.clone();
                            }
                            _ => {}
                        }
                    }
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::MathFence {
                            is_closing: true,
                            block_lines,
                            closed: true,
                        },
                        inlines: Vec::new(),
                    });
                    math_fence_start = None;
                } else {
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::MathLine {
                            block_lines: start_line..(line_ix + 1),
                        },
                        inlines: Vec::new(),
                    });
                }
                continue;
            }

            if let Some(start_line) = svg_start {
                if text.contains("</svg>") {
                    let block_lines = start_line..(line_ix + 1);
                    for patch in &mut lines[start_line..line_ix] {
                        if let LineKind::HtmlSvg {
                            block_lines: bl,
                            closed,
                        } = &mut patch.kind
                        {
                            *bl = block_lines.clone();
                            *closed = true;
                        }
                    }
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::HtmlSvg {
                            block_lines,
                            closed: true,
                        },
                        inlines: Vec::new(),
                    });
                    svg_start = None;
                } else {
                    lines.push(LineSyntax {
                        doc_range,
                        kind: LineKind::HtmlSvg {
                            block_lines: start_line..(line_ix + 1),
                            closed: false,
                        },
                        inlines: Vec::new(),
                    });
                }
                continue;
            }

            if let Some((marker_byte, marker_len, info)) =
                parse_opening_fence(text, doc_range.start)
            {
                fence = Some(FenceState {
                    start_line: line_ix,
                    marker_byte,
                    marker_len,
                });
                lines.push(LineSyntax {
                    doc_range,
                    kind: LineKind::CodeFence {
                        is_closing: false,
                        info,
                        block_lines: line_ix..(line_ix + 1),
                        closed: false,
                    },
                    inlines: Vec::new(),
                });
                continue;
            }

            if let Some(content) = parse_single_line_math(text, doc_range.start) {
                lines.push(LineSyntax {
                    doc_range,
                    kind: LineKind::MathSingleLine { content },
                    inlines: Vec::new(),
                });
                continue;
            }

            if text.trim() == "$$" {
                math_fence_start = Some(line_ix);
                lines.push(LineSyntax {
                    doc_range,
                    kind: LineKind::MathFence {
                        is_closing: false,
                        block_lines: line_ix..(line_ix + 1),
                        closed: false,
                    },
                    inlines: Vec::new(),
                });
                continue;
            }

            let trimmed = text.trim_start();
            if trimmed.starts_with("<svg")
                && trimmed
                    .as_bytes()
                    .get(4)
                    .is_some_and(|b| matches!(b, b' ' | b'>' | b'\t'))
            {
                let closed = text.contains("</svg>");
                if !closed {
                    svg_start = Some(line_ix);
                }
                lines.push(LineSyntax {
                    doc_range,
                    kind: LineKind::HtmlSvg {
                        block_lines: line_ix..(line_ix + 1),
                        closed,
                    },
                    inlines: Vec::new(),
                });
                continue;
            }

            let kind = classify_line(text, doc_range.start);
            let scan_start = match &kind {
                LineKind::Heading { prefix, .. } => prefix.end,
                LineKind::Quote { prefix, .. } => prefix.end,
                LineKind::ListItem { marker, .. } => marker.end,
                LineKind::TaskItem {
                    checkbox_trailing, ..
                } => checkbox_trailing.end,
                LineKind::HorizontalRule => doc_range.end,
                _ => doc_range.start,
            };

            let inlines = if scan_start < doc_range.end {
                let rel_start = scan_start - doc_range.start;
                scan_inlines(&text[rel_start..], scan_start)
            } else {
                Vec::new()
            };

            lines.push(LineSyntax {
                doc_range,
                kind,
                inlines,
            });
        }

        // If a fenced block is unclosed at EOF, update its `block_lines` range to EOF
        // while keeping `closed = false` so content lines at EOF are never hidden.
        if let Some(open) = fence {
            let block_lines = open.start_line..count;
            for patch in &mut lines[open.start_line..count] {
                match &mut patch.kind {
                    LineKind::CodeFence {
                        block_lines: bl,
                        closed,
                        ..
                    } => {
                        *bl = block_lines.clone();
                        *closed = false;
                    }
                    LineKind::CodeLine { block_lines: bl } => {
                        *bl = block_lines.clone();
                    }
                    _ => {}
                }
            }
        }

        // If a math block is unclosed at EOF, update its `block_lines` range to EOF
        // while keeping `closed = false` so content lines at EOF are never hidden.
        if let Some(start_line) = math_fence_start {
            let block_lines = start_line..count;
            for patch in &mut lines[start_line..count] {
                match &mut patch.kind {
                    LineKind::MathFence {
                        block_lines: bl,
                        closed,
                        ..
                    } => {
                        *bl = block_lines.clone();
                        *closed = false;
                    }
                    LineKind::MathLine { block_lines: bl } => {
                        *bl = block_lines.clone();
                    }
                    _ => {}
                }
            }
        }

        // If an inline `<svg` block is unclosed at EOF, keep `closed = false` so content stays visible.
        if let Some(start_line) = svg_start {
            let block_lines = start_line..count;
            for patch in &mut lines[start_line..count] {
                if let LineKind::HtmlSvg {
                    block_lines: bl,
                    closed,
                } = &mut patch.kind
                {
                    *bl = block_lines.clone();
                    *closed = false;
                }
            }
        }

        // Post-pass: group Obsidian callouts (`> [!NOTE] Optional title` + following `> ...` lines).
        let mut c_ix = 0usize;
        while c_ix < count {
            let parsed_callout = match &lines[c_ix].kind {
                LineKind::Quote { depth: 1, prefix } => {
                    parse_callout_header(buffer.as_str(), &lines[c_ix].doc_range, prefix)
                }
                _ => None,
            };
            if let Some((kind, prefix, tag, title)) = parsed_callout {
                let mut end = c_ix + 1;
                while end < count {
                    if matches!(lines[end].kind, LineKind::Quote { depth: 1, .. }) {
                        end += 1;
                    } else {
                        break;
                    }
                }
                let block_lines = c_ix..end;
                let title_inlines = title
                    .as_ref()
                    .map(|tr| scan_inlines(&buffer.as_str()[tr.clone()], tr.start))
                    .unwrap_or_default();
                lines[c_ix].kind = LineKind::CalloutHeader {
                    kind,
                    prefix,
                    tag,
                    title,
                    block_lines: block_lines.clone(),
                };
                lines[c_ix].inlines = title_inlines;
                for body_line in &mut lines[(c_ix + 1)..end] {
                    if let LineKind::Quote { prefix: bp, .. } = body_line.kind.clone() {
                        body_line.kind = LineKind::CalloutBody {
                            kind,
                            prefix: bp,
                            block_lines: block_lines.clone(),
                        };
                    }
                }
                c_ix = end;
                continue;
            }
            c_ix += 1;
        }

        // Post-pass: group consecutive GFM pipe-table lines (`header`, `| --- |`, `body...`).
        let mut i = 0usize;
        while i + 1 < count {
            if lines[i].kind == LineKind::Body && lines[i + 1].kind == LineKind::Body {
                let header_text = &buffer.as_str()[lines[i].doc_range.clone()];
                let delim_text = &buffer.as_str()[lines[i + 1].doc_range.clone()];
                if header_text.contains('|') {
                    if let Some(alignments) = parse_table_delimiter(delim_text) {
                        let header_cells = parse_table_cells(header_text, lines[i].doc_range.start);
                        if header_cells.len() == alignments.len() {
                            let mut end = i + 2;
                            while end < count && lines[end].kind == LineKind::Body {
                                let row_text = &buffer.as_str()[lines[end].doc_range.clone()];
                                if row_text.trim().is_empty() || !row_text.contains('|') {
                                    break;
                                }
                                end += 1;
                            }
                            let block_lines = i..end;
                            for (r, line) in lines[i..end].iter_mut().enumerate() {
                                line.kind = LineKind::TableRow {
                                    block_lines: block_lines.clone(),
                                    row_index: r,
                                    alignments: alignments.clone(),
                                };
                                if r == 1 {
                                    line.inlines.clear();
                                }
                            }
                            i = end;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }

        Self { lines }
    }
}

fn parse_callout_header(
    full_text: &str,
    doc_range: &Range<usize>,
    prefix: &Range<usize>,
) -> Option<(
    CalloutKind,
    Range<usize>,
    Range<usize>,
    Option<Range<usize>>,
)> {
    let rest_start = prefix.end;
    let rest = full_text.get(rest_start..doc_range.end)?;
    if !rest.starts_with("[!") {
        return None;
    }
    let close = rest.find(']')?;
    let raw_tag = &rest[2..close];
    if raw_tag.is_empty() || !raw_tag.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let kind = CalloutKind::from_tag(raw_tag)?;
    let mut after_close = close + 1;
    // Allow Obsidian fold marker (`+` / `-`) right after `]`.
    if rest
        .as_bytes()
        .get(after_close)
        .is_some_and(|b| matches!(*b, b'+' | b'-'))
    {
        after_close += 1;
    }
    let tail = &rest[after_close..];
    let title_lead = tail.len() - tail.trim_start_matches([' ', '\t']).len();
    let title_trimmed = tail.trim();
    let (tag_end, title) = if title_trimmed.is_empty() {
        (doc_range.end, None)
    } else {
        let t_start = rest_start + after_close + title_lead;
        (t_start, Some(t_start..(t_start + title_trimmed.len())))
    };
    Some((kind, prefix.clone(), rest_start..tag_end, title))
}

/// Split a GFM pipe-table row into trimmed cell UTF-8 byte ranges relative to `base`.
///
/// Respects escaped pipes (`\|`) and pipes inside inline backtick spans (`` `a | b` ``).
pub fn parse_table_cells(line: &str, base: usize) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    if start < end && bytes[start] == b'|' {
        start += 1;
    }
    if end > start && bytes[end - 1] == b'|' {
        // Only strip trailing `|` if it is not escaped by an odd number of backslashes.
        let mut bs = 0usize;
        let mut k = end - 1;
        while k > start && bytes[k - 1] == b'\\' {
            bs += 1;
            k -= 1;
        }
        if bs.is_multiple_of(2) {
            end -= 1;
        }
    }

    let mut cells = Vec::new();
    let mut cell_start = start;
    let mut i = start;
    while i < end {
        let b = bytes[i];
        if b == b'\\' && i + 1 < end {
            i += 2;
            continue;
        }
        if b == b'`' {
            let run = count_run(bytes, i, b'`');
            if let Some(close) = find_closing_backticks(&bytes[..end], i + run, run) {
                i = close + run;
                continue;
            }
            i += run;
            continue;
        }
        if b == b'|' {
            cells.push(trim_byte_range(bytes, base, cell_start, i));
            cell_start = i + 1;
        }
        i += 1;
    }
    cells.push(trim_byte_range(bytes, base, cell_start, end));
    cells
}

fn trim_byte_range(bytes: &[u8], base: usize, mut s: usize, mut e: usize) -> Range<usize> {
    while s < e && matches!(bytes[s], b' ' | b'\t') {
        s += 1;
    }
    while e > s && matches!(bytes[e - 1], b' ' | b'\t') {
        e -= 1;
    }
    (base + s)..(base + e)
}

fn parse_table_delimiter(line: &str) -> Option<Vec<TableAlign>> {
    if !line.contains('|') {
        return None;
    }
    let cells = parse_table_cells(line, 0);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for range in cells {
        let cell = &line[range];
        if cell.is_empty() {
            return None;
        }
        let left_colon = cell.starts_with(':');
        let right_colon = cell.ends_with(':');
        let inner = cell.strip_prefix(':').unwrap_or(cell);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        if inner.is_empty() || !inner.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left_colon, right_colon) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        aligns.push(align);
    }
    Some(aligns)
}

fn parse_single_line_math(line: &str, base: usize) -> Option<Range<usize>> {
    let lead_ws = line.len() - line.trim_start().len();
    let trimmed = line.trim();
    if trimmed.len() <= 4 || !trimmed.starts_with("$$") || !trimmed.ends_with("$$") {
        return None;
    }
    let inner_raw = &trimmed[2..(trimmed.len() - 2)];
    let inner = inner_raw.trim();
    if inner.is_empty() || inner.contains("$$") {
        return None;
    }
    let inner_lead = inner_raw.len() - inner_raw.trim_start().len();
    let start = base + lead_ws + 2 + inner_lead;
    Some(start..(start + inner.len()))
}

fn parse_opening_fence(line: &str, base: usize) -> Option<(u8, usize, Option<Range<usize>>)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut spaces = 0;
    while i < bytes.len() && bytes[i] == b' ' && spaces < 3 {
        i += 1;
        spaces += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let ch = bytes[i];
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let start = i;
    while i < bytes.len() && bytes[i] == ch {
        i += 1;
    }
    let len = i - start;
    if len < 3 {
        return None;
    }
    // Backtick info strings cannot contain backticks (CommonMark).
    if ch == b'`' && bytes[i..].contains(&b'`') {
        return None;
    }
    let info_trimmed = line[i..].trim();
    let info = if info_trimmed.is_empty() {
        None
    } else {
        let lead = line[i..].find(|c: char| !c.is_whitespace()).unwrap_or(0);
        let info_start = base + i + lead;
        Some(info_start..(info_start + info_trimmed.len()))
    };
    Some((ch, len, info))
}

fn is_closing_fence(line: &str, marker_byte: u8, min_len: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    let leading_spaces = line.len() - trimmed.len();
    if leading_spaces > 3 {
        return false;
    }
    // Also allow closing fence prefixed by quote markers (e.g. `> ``` `).
    let mut rest = trimmed;
    while let Some(after) = rest.strip_prefix('>') {
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == marker_byte {
        i += 1;
    }
    if i < min_len {
        return false;
    }
    bytes[i..].iter().all(|b| *b == b' ' || *b == b'\t')
}

fn classify_line(line: &str, base: usize) -> LineKind {
    let bytes = line.as_bytes();

    // Horizontal rule: 3+ of `-`, `*`, `_` with optional spaces/tabs.
    if is_horizontal_rule(line) {
        return LineKind::HorizontalRule;
    }

    // ATX Heading: up to 3 leading spaces, 1..=6 `#`, followed by space/tab.
    // A line consisting only of `#`s without trailing whitespace stays Body.
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' && i < 3 {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'#' {
        let hash_start = i;
        while i < bytes.len() && bytes[i] == b'#' {
            i += 1;
        }
        let level = i - hash_start;
        if (1..=6).contains(&level) && i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            return LineKind::Heading {
                level: level as u8,
                prefix: (base + hash_start)..(base + i),
            };
        }
    }

    // Quote: `> `, `> > `, and list-nested `- > text`.
    if let Some((depth, prefix_end)) = parse_quote_prefix(line) {
        return LineKind::Quote {
            depth,
            prefix: base..(base + prefix_end),
        };
    }

    // Indentation for list/task items.
    let indent = line
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    let after_indent = &bytes[indent..];

    // Unordered list or task item: `- `, `* `, `+ `.
    if after_indent.len() >= 2
        && matches!(after_indent[0], b'-' | b'*' | b'+')
        && (after_indent[1] == b' ' || after_indent[1] == b'\t')
    {
        let marker_start = base + indent;
        let marker_end = marker_start + 2;
        let rest = &after_indent[2..];
        if rest.len() >= 3
            && rest[0] == b'['
            && matches!(rest[1], b' ' | b'x' | b'X')
            && rest[2] == b']'
            && (rest.len() == 3 || rest[3] == b' ' || rest[3] == b'\t')
        {
            let checked = rest[1] != b' ';
            let cb_start = marker_end;
            let cb_end = cb_start + 3;
            let trailing_end = if rest.len() > 3 && (rest[3] == b' ' || rest[3] == b'\t') {
                cb_end + 1
            } else {
                cb_end
            };
            return LineKind::TaskItem {
                indent,
                list_marker: marker_start..marker_end,
                checkbox: cb_start..cb_end,
                checkbox_trailing: cb_start..trailing_end,
                checked,
            };
        }
        return LineKind::ListItem {
            indent,
            marker: marker_start..marker_end,
            ordered: false,
        };
    }

    // Ordered list item: `1. ` or `1) `.
    let mut digits = 0;
    while digits < after_indent.len() && digits < 9 && after_indent[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits > 0
        && digits + 1 < after_indent.len()
        && matches!(after_indent[digits], b'.' | b')')
        && (after_indent[digits + 1] == b' ' || after_indent[digits + 1] == b'\t')
    {
        let marker_start = base + indent;
        let marker_end = marker_start + digits + 2;
        return LineKind::ListItem {
            indent,
            marker: marker_start..marker_end,
            ordered: true,
        };
    }

    LineKind::Body
}

fn parse_quote_prefix(line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    // Allow optional list bullet before quote (`- > text`).
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i + 2 < bytes.len()
        && matches!(bytes[i], b'-' | b'*' | b'+')
        && bytes[i + 1] == b' '
        && bytes[i + 2] == b'>'
    {
        i += 2;
    }
    let mut depth = 0usize;
    while i < bytes.len() && bytes[i] == b'>' {
        depth += 1;
        i += 1;
        if i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
    }
    if depth > 0 {
        Some((depth, i))
    } else {
        None
    }
}

fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker = None;
    let mut count = 0usize;
    for b in trimmed.bytes() {
        if b == b' ' || b == b'\t' {
            continue;
        }
        if matches!(b, b'-' | b'*' | b'_') {
            match marker {
                None => marker = Some(b),
                Some(m) if m == b => {}
                Some(_) => return false,
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

/// Scan a single line slice (outside fenced code blocks) for inline spans.
///
/// Returned spans are sorted by `full.start` and non-overlapping.
pub fn scan_inlines(text: &str, base: usize) -> Vec<InlineSpan> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut spans = Vec::new();
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        // Backslash escape (`\*`, `\[`, `\\`, etc.): hide only `\`.
        if b == b'\\' && i + 1 < len && is_ascii_escapable(bytes[i + 1]) {
            spans.push(InlineSpan::Escape {
                full: (base + i)..(base + i + 2),
                slash: (base + i)..(base + i + 1),
            });
            i += 2;
            continue;
        }

        // Inline code span: `` `...` `` (multi-backtick aware).
        if b == b'`' {
            let open_len = count_run(bytes, i, b'`');
            if let Some(close_start) = find_closing_backticks(bytes, i + open_len, open_len) {
                let close_end = close_start + open_len;
                spans.push(InlineSpan::Code {
                    full: (base + i)..(base + close_end),
                    open: (base + i)..(base + i + open_len),
                    content: (base + i + open_len)..(base + close_start),
                    close: (base + close_start)..(base + close_end),
                });
                i = close_end;
                continue;
            }
            i += open_len;
            continue;
        }

        // Inline math: `$expr$` (not `$$`, not `\$`, not currency like `$5 and $10`).
        if b == b'$' {
            if i + 1 < len && bytes[i + 1] != b'$' && !matches!(bytes[i + 1], b' ' | b'\t') {
                if let Some(close_idx) = find_inline_math_close(bytes, i + 1) {
                    spans.push(InlineSpan::Math {
                        full: (base + i)..(base + close_idx + 1),
                        open: (base + i)..(base + i + 1),
                        content: (base + i + 1)..(base + close_idx),
                        close: (base + close_idx)..(base + close_idx + 1),
                    });
                    i = close_idx + 1;
                    continue;
                }
            }
            if i + 1 < len && bytes[i + 1] == b'$' {
                i += count_run(bytes, i, b'$');
                continue;
            }
        }

        // Image: `![alt](url)` or `![[target]]` / `![[target|alias]]`.
        if b == b'!' && i + 1 < len && bytes[i + 1] == b'[' {
            if i + 2 < len && bytes[i + 2] == b'[' {
                if let Some((end, target, alias)) = parse_wikilink(text, i + 1, base) {
                    spans.push(InlineSpan::Image {
                        full: (base + i)..end,
                        alt: alias.unwrap_or_else(|| target.clone()),
                        url: target,
                        is_wikilink: true,
                    });
                    i = end - base;
                    continue;
                }
            } else if let Some((end, label, url)) = parse_link(text, i + 1, base) {
                spans.push(InlineSpan::Image {
                    full: (base + i)..end,
                    alt: label,
                    url,
                    is_wikilink: false,
                });
                i = end - base;
                continue;
            }
        }

        // Wikilink: `[[target]]` or `[[target|alias]]`.
        if b == b'[' && i + 1 < len && bytes[i + 1] == b'[' {
            if let Some((end, target, alias)) = parse_wikilink(text, i, base) {
                spans.push(InlineSpan::WikiLink {
                    full: (base + i)..end,
                    open: (base + i)..(base + i + 2),
                    target,
                    alias,
                    close: (end - 2)..end,
                });
                i = end - base;
                continue;
            }
        }

        // Standard Markdown link: `[label](url)` (balanced parens; skips `[ref]: url`).
        if b == b'[' {
            if let Some((end, label, url)) = parse_link(text, i, base) {
                spans.push(InlineSpan::Link {
                    full: (base + i)..end,
                    open_bracket: (base + i)..(base + i + 1),
                    label: label.clone(),
                    close_to_end: label.end..end,
                    url,
                });
                i = end - base;
                continue;
            }
        }

        // Highlight: `==...==`.
        if b == b'=' && i + 1 < len && bytes[i + 1] == b'=' {
            if let Some(close_start) = find_delimiter(bytes, i + 2, b"==", true) {
                if close_start > i + 2 {
                    spans.push(InlineSpan::Highlight {
                        full: (base + i)..(base + close_start + 2),
                        open: (base + i)..(base + i + 2),
                        content: (base + i + 2)..(base + close_start),
                        close: (base + close_start)..(base + close_start + 2),
                    });
                    i = close_start + 2;
                    continue;
                }
            }
        }

        // Strikethrough: `~~...~~`.
        if b == b'~' && i + 1 < len && bytes[i + 1] == b'~' {
            if let Some(close_start) = find_delimiter(bytes, i + 2, b"~~", true) {
                if close_start > i + 2 {
                    spans.push(InlineSpan::Strike {
                        full: (base + i)..(base + close_start + 2),
                        open: (base + i)..(base + i + 2),
                        content: (base + i + 2)..(base + close_start),
                        close: (base + close_start)..(base + close_start + 2),
                    });
                    i = close_start + 2;
                    continue;
                }
            }
        }

        // Emphasis: `***`, `**`, `*`, `___`, `__`, `_`.
        if b == b'*' || b == b'_' {
            let run_len = count_run(bytes, i, b);
            // Word-internal `_` should not trigger italic (`foo_bar_baz`).
            let prev_is_word = i > 0 && is_word_byte(bytes[i - 1]);
            let next_is_space = i + run_len >= len || bytes[i + run_len].is_ascii_whitespace();
            if !(b == b'_' && prev_is_word) && !next_is_space {
                if run_len >= 3 {
                    let delim = [b, b, b];
                    if let Some(close_start) = find_closing_emph(bytes, i + 3, &delim, b) {
                        if close_start > i + 3 {
                            spans.push(InlineSpan::BoldItalic {
                                full: (base + i)..(base + close_start + 3),
                                open: (base + i)..(base + i + 3),
                                content: (base + i + 3)..(base + close_start),
                                close: (base + close_start)..(base + close_start + 3),
                            });
                            i = close_start + 3;
                            continue;
                        }
                    }
                }
                if run_len >= 2 {
                    let delim = [b, b];
                    if let Some(close_start) = find_closing_emph(bytes, i + 2, &delim, b) {
                        if close_start > i + 2 {
                            spans.push(InlineSpan::Bold {
                                full: (base + i)..(base + close_start + 2),
                                open: (base + i)..(base + i + 2),
                                content: (base + i + 2)..(base + close_start),
                                close: (base + close_start)..(base + close_start + 2),
                            });
                            i = close_start + 2;
                            continue;
                        }
                    }
                }
                if run_len == 1 {
                    let delim = [b];
                    if let Some(close_start) = find_closing_emph(bytes, i + 1, &delim, b) {
                        if close_start > i + 1 {
                            spans.push(InlineSpan::Italic {
                                full: (base + i)..(base + close_start + 1),
                                open: (base + i)..(base + i + 1),
                                content: (base + i + 1)..(base + close_start),
                                close: (base + close_start)..(base + close_start + 1),
                            });
                            i = close_start + 1;
                            continue;
                        }
                    }
                }
            }
            i += run_len;
            continue;
        }

        // Advance by one UTF-8 character.
        let ch = text[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
    }

    spans
}

fn is_ascii_escapable(b: u8) -> bool {
    matches!(
        b,
        b'\\'
            | b'`'
            | b'*'
            | b'_'
            | b'{'
            | b'}'
            | b'['
            | b']'
            | b'('
            | b')'
            | b'#'
            | b'+'
            | b'-'
            | b'.'
            | b'!'
            | b'|'
            | b'>'
            | b'<'
            | b'~'
            | b'='
    )
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

fn count_run(bytes: &[u8], start: usize, ch: u8) -> usize {
    let mut i = start;
    while i < bytes.len() && bytes[i] == ch {
        i += 1;
    }
    i - start
}

fn find_closing_backticks(bytes: &[u8], from: usize, open_len: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = count_run(bytes, i, b'`');
            if run == open_len {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn find_delimiter(bytes: &[u8], from: usize, delim: &[u8], skip_escaped: bool) -> Option<usize> {
    let mut i = from;
    while i + delim.len() <= bytes.len() {
        if skip_escaped && bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let run = count_run(bytes, i, b'`');
            if let Some(close) = find_closing_backticks(bytes, i + run, run) {
                i = close + run;
                continue;
            }
        }
        if &bytes[i..i + delim.len()] == delim {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_closing_emph(bytes: &[u8], from: usize, delim: &[u8], ch: u8) -> Option<usize> {
    let mut i = from;
    while i + delim.len() <= bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let run = count_run(bytes, i, b'`');
            if let Some(close) = find_closing_backticks(bytes, i + run, run) {
                i = close + run;
                continue;
            }
        }
        if &bytes[i..i + delim.len()] == delim {
            let prev_space = i == 0 || bytes[i - 1].is_ascii_whitespace();
            let after = i + delim.len();
            let next_word = after < bytes.len() && is_word_byte(bytes[after]);
            if !prev_space && !(ch == b'_' && next_word) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Parse `[label](url)` with balanced parentheses in URL.
/// Rejects unclosed links and reference link definitions `[label]: url`.
fn parse_link(
    text: &str,
    open_idx: usize,
    base: usize,
) -> Option<(usize, Range<usize>, Range<usize>)> {
    let bytes = text.as_bytes();
    if bytes.get(open_idx) != Some(&b'[') {
        return None;
    }
    let mut i = open_idx + 1;
    let mut bracket_depth = 1usize;
    while i < bytes.len() && bracket_depth > 0 {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            bracket_depth += 1;
        } else if bytes[i] == b']' {
            bracket_depth -= 1;
            if bracket_depth == 0 {
                break;
            }
        }
        i += 1;
    }
    if bracket_depth != 0 {
        return None;
    }
    let label_end = i;
    // Must be immediately followed by `(`.
    if bytes.get(label_end + 1) != Some(&b'(') {
        return None;
    }
    let url_start = label_end + 2;
    let mut j = url_start;
    let mut paren_depth = 1usize;
    while j < bytes.len() && paren_depth > 0 {
        if bytes[j] == b'\\' {
            j += 2;
            continue;
        }
        if bytes[j] == b'(' {
            paren_depth += 1;
        } else if bytes[j] == b')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                return Some((
                    base + j + 1,
                    (base + open_idx + 1)..(base + label_end),
                    (base + url_start)..(base + j),
                ));
            }
        }
        j += 1;
    }
    None
}

fn parse_wikilink(
    text: &str,
    open_idx: usize,
    base: usize,
) -> Option<(usize, Range<usize>, Option<Range<usize>>)> {
    let bytes = text.as_bytes();
    if bytes.get(open_idx) != Some(&b'[') || bytes.get(open_idx + 1) != Some(&b'[') {
        return None;
    }
    let mut i = open_idx + 2;
    let mut pipe: Option<usize> = None;
    while i + 1 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b']' {
            if i == open_idx + 2 {
                return None;
            }
            let (target, alias) = match pipe {
                Some(p) => (
                    (base + open_idx + 2)..(base + p),
                    Some((base + p + 1)..(base + i)),
                ),
                None => ((base + open_idx + 2)..(base + i), None),
            };
            return Some((base + i + 2, target, alias));
        }
        if bytes[i] == b'|' && pipe.is_none() {
            pipe = Some(i);
        }
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            return None;
        }
        i += 1;
    }
    None
}

fn find_inline_math_close(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'$' {
            let prev = bytes[i - 1];
            let next_bad = bytes
                .get(i + 1)
                .is_some_and(|n| *n == b'$' || n.is_ascii_digit());
            if i > start && !matches!(prev, b' ' | b'\t') && !next_bad {
                return Some(i);
            }
            return None;
        }
        i += 1;
    }
    None
}
