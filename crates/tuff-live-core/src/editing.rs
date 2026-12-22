//! Pure-Rust Markdown editing helpers shared across UI backends (GPUI, CPUI, etc.).

use std::ops::Range;

use crate::buffer::TextBuffer;
use crate::syntax::{DocumentSyntax, LineKind};

/// Whether `line_ix` is an unordered/ordered list item or task item.
pub fn is_list_line(syntax: &DocumentSyntax, line_ix: usize) -> bool {
    matches!(
        syntax.lines.get(line_ix).map(|l| &l.kind),
        Some(LineKind::ListItem { .. } | LineKind::TaskItem { .. })
    )
}

/// Compute smart list/task continuation (or empty-item exit) when pressing Enter at `head`.
///
/// Returns `Some((doc_range_to_replace, replacement_text))` when smart list handling
/// applies, or `None` when a plain `\n` should be inserted.
pub fn smart_newline_edit(
    buffer: &TextBuffer,
    syntax: &DocumentSyntax,
    head: usize,
) -> Option<(Range<usize>, String)> {
    let line_ix = buffer.byte_to_line(head);
    let line_range = buffer.line_range(line_ix);
    match syntax.lines.get(line_ix).map(|l| &l.kind) {
        Some(LineKind::TaskItem {
            list_marker,
            checkbox_trailing,
            ..
        }) if head >= checkbox_trailing.end => {
            if buffer
                .slice(checkbox_trailing.end..line_range.end)
                .trim()
                .is_empty()
            {
                Some((line_range, String::new()))
            } else {
                let indent = buffer.slice(line_range.start..list_marker.start);
                let bullet = buffer.slice(list_marker.clone());
                Some((head..head, format!("\n{indent}{bullet}[ ] ")))
            }
        }
        Some(LineKind::ListItem {
            marker, ordered, ..
        }) if head >= marker.end => {
            if buffer.slice(marker.end..line_range.end).trim().is_empty() {
                Some((line_range, String::new()))
            } else {
                let indent = buffer.slice(line_range.start..marker.start);
                let marker_text = buffer.slice(marker.clone());
                let next_marker = if *ordered {
                    let trimmed = marker_text.trim_end();
                    let delim = trimmed.chars().last().unwrap_or('.');
                    let num_str = &trimmed[..trimmed.len().saturating_sub(delim.len_utf8())];
                    let num = num_str.parse::<usize>().unwrap_or(1);
                    format!("{}{delim} ", num + 1)
                } else {
                    marker_text.to_owned()
                };
                Some((head..head, format!("\n{indent}{next_marker}")))
            }
        }
        _ => None,
    }
}

/// Number of leading bytes to remove when outdenting `line_ix`.
///
/// Removes `1` byte for a leading `\t`, up to `2` spaces on list lines, and up to `4`
/// spaces on all other lines.
pub fn outdent_remove_len(buffer: &TextBuffer, syntax: &DocumentSyntax, line_ix: usize) -> usize {
    let line_range = buffer.line_range(line_ix);
    let max_spaces = if is_list_line(syntax, line_ix) { 2 } else { 4 };
    let line_text = buffer.slice(line_range);
    if line_text.starts_with('\t') {
        1
    } else {
        line_text
            .bytes()
            .take(max_spaces)
            .take_while(|b| *b == b' ')
            .count()
    }
}

/// Compute the single-byte edit to toggle a Markdown task checkbox `[ ]` / `[x]` at `[`.
///
/// Returns `(check_range, replacement, new_checked_state)` if `bracket_offset` points at
/// a valid checkbox marker.
pub fn toggle_checkbox_edit(
    buffer: &TextBuffer,
    bracket_offset: usize,
) -> Option<(Range<usize>, &'static str, bool)> {
    let bytes = buffer.as_str().as_bytes();
    if bracket_offset + 2 >= bytes.len()
        || bytes[bracket_offset] != b'['
        || bytes[bracket_offset + 2] != b']'
    {
        return None;
    }
    let check_pos = bracket_offset + 1;
    let (replacement, checked) = match bytes[check_pos] {
        b' ' => ("x", true),
        b'x' | b'X' => (" ", false),
        _ => return None,
    };
    Some((check_pos..(check_pos + 1), replacement, checked))
}
