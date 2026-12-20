use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatAction {
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    Code,
    Link,
    Wikilink,
    Heading,
    Quote,
    Callout,
    List,
    TaskList,
    CodeBlock,
    Math,
    Table,
    Rule,
}

/// Applies a formatting action to `text` for the UTF-8 byte range
/// `selection` and returns the byte range to select afterwards.
///
/// Everything below indexes bytes, which is what `selection` already is; the
/// old char-index pipeline (`text[..byte].chars().count()` and back) walked
/// the whole document twice per click just to find the selected line. Line
/// lookups now scan back to the previous `\n` and forward to the next one, so
/// the cost follows the selection, not the note.
pub fn apply(text: &mut String, selection: Range<usize>, action: FormatAction) -> Range<usize> {
    let from = selection.start.min(text.len());
    let to = selection.end.max(selection.start).min(text.len());
    match action {
        FormatAction::Bold => wrap(text, from, to, "**", "**"),
        FormatAction::Italic => wrap(text, from, to, "*", "*"),
        FormatAction::Strikethrough => wrap(text, from, to, "~~", "~~"),
        FormatAction::Highlight => wrap(text, from, to, "==", "=="),
        FormatAction::Code => wrap(text, from, to, "`", "`"),
        FormatAction::Link => link(text, from, to),
        FormatAction::Wikilink => wikilink(text, from, to),
        FormatAction::CodeBlock => code_block(text, from, to),
        FormatAction::Math => math(text, from, to),
        FormatAction::Table => table(text, from, to),
        FormatAction::Rule => rule(text, from, to),
        FormatAction::Heading => toggle_heading(text, from, to),
        FormatAction::Quote => toggle_prefix(text, from, to, "> "),
        FormatAction::Callout => callout(text, from, to),
        FormatAction::List => toggle_prefix(text, from, to, "- "),
        FormatAction::TaskList => toggle_prefix(text, from, to, "- [ ] "),
    }
}

fn wrap(text: &mut String, from: usize, to: usize, before: &str, after: &str) -> Range<usize> {
    let mut insert = String::with_capacity(before.len() + (to - from) + after.len());
    insert.push_str(before);
    insert.push_str(&text[from..to]);
    insert.push_str(after);
    let caret = if from == to {
        from + before.len()
    } else {
        from + insert.len()
    };
    text.replace_range(from..to, &insert);
    caret..caret
}

fn link(text: &mut String, from: usize, to: usize) -> Range<usize> {
    if from == to {
        let insert = "[текст](url)";
        text.replace_range(from..to, insert);
        // Selects the placeholder word itself, not its Cyrillic char count.
        let start = from + 1;
        start..start + "текст".len()
    } else {
        let selected_len = to - from;
        let mut insert = String::with_capacity(selected_len + 9);
        insert.push('[');
        insert.push_str(&text[from..to]);
        insert.push_str("](url)");
        let start = from + selected_len + 3;
        text.replace_range(from..to, &insert);
        start..start + 3
    }
}

fn code_block(text: &mut String, from: usize, to: usize) -> Range<usize> {
    let mut insert = String::with_capacity((to - from) + 8);
    insert.push_str("```\n");
    insert.push_str(&text[from..to]);
    insert.push_str("\n```");
    let caret = if from == to {
        from + 4
    } else {
        from + insert.len()
    };
    text.replace_range(from..to, &insert);
    caret..caret
}

fn wikilink(text: &mut String, from: usize, to: usize) -> Range<usize> {
    if from == to {
        let placeholder = "заметка";
        let insert = format!("[[{placeholder}]]");
        text.replace_range(from..to, &insert);
        let start = from + 2;
        start..start + placeholder.len()
    } else {
        let selected_len = to - from;
        let insert = format!("[[{}]]", &text[from..to]);
        text.replace_range(from..to, &insert);
        let caret = from + selected_len + 4;
        caret..caret
    }
}

fn callout(text: &mut String, from: usize, to: usize) -> Range<usize> {
    let prefix = if from == 0 || text[..from].ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let insert = if from == to {
        format!("{prefix}> [!NOTE]\n> ")
    } else {
        let body = text[from..to]
            .split('\n')
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        format!("{prefix}> [!NOTE]\n{body}")
    };
    let caret = from + insert.len();
    text.replace_range(from..to, &insert);
    caret..caret
}

fn table(text: &mut String, from: usize, to: usize) -> Range<usize> {
    let prefix = if from == 0 || text[..from].ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let header = "Заголовок 1";
    let insert =
        format!("{prefix}| {header} | Заголовок 2 |\n| --- | --- |\n| Ячейка 1 | Ячейка 2 |\n");
    text.replace_range(from..to, &insert);
    let start = from + prefix.len() + 2;
    start..start + header.len()
}

fn math(text: &mut String, from: usize, to: usize) -> Range<usize> {
    if from < to && !text[from..to].contains('\n') {
        wrap(text, from, to, "$", "$")
    } else {
        wrap(text, from, to, "$$\n", "\n$$")
    }
}

fn rule(text: &mut String, from: usize, to: usize) -> Range<usize> {
    let char_before = if from > 0 {
        text[..from].chars().next_back()
    } else {
        Some('\n')
    };
    let prefix = if char_before == Some('\n') { "" } else { "\n" };
    let caret = from + prefix.len() + 3;
    text.replace_range(from..to, &format!("{prefix}---\n"));
    caret..caret
}

/// Byte range of the whole lines the byte range `from..to` covers.
///
/// `start` is the beginning of the line holding `from`; `end` is one past the
/// newline closing the last selected line, or `text.len()`. Both edges come
/// from scanning left/right until the nearest newline, so this is O(line).
fn line_window(text: &str, from: usize, to: usize) -> (usize, usize) {
    let start = text[..from].rfind('\n').map_or(0, |at| at + 1);
    // `to` is exclusive: the byte before it is the last one in the selection.
    // A selection ending right after a newline therefore stops on that line
    // and does not pick up the empty line that follows a trailing newline.
    let last = if to > from { to - 1 } else { from };
    let end = match text.as_bytes()[last..]
        .iter()
        .position(|byte| *byte == b'\n')
    {
        Some(at) => last + at + 1,
        None => text.len(),
    };
    (start, end)
}

/// Byte starts of every line in `start..end`, the first one being `start`.
///
/// Only the window is scanned: that is the whole point of the rewrite.
fn window_line_starts(text: &str, start: usize, end: usize) -> Vec<usize> {
    let mut starts = vec![start];
    let bytes = text.as_bytes();
    let mut at = start;
    while let Some(offset) = bytes[at..end].iter().position(|byte| *byte == b'\n') {
        at += offset + 1;
        if at < end {
            starts.push(at);
        }
    }
    starts
}

/// One line without its `\n`. A `\r` in front of it stays: CRLF notes keep
/// their line endings because only the prefix range is ever replaced.
fn line_text(text: &str, start: usize, end: usize) -> &str {
    let end = if end > start && text.as_bytes()[end - 1] == b'\n' {
        end - 1
    } else {
        end
    };
    &text[start..end]
}

struct Edit {
    start: usize,
    end: usize,
    insert: String,
}

/// Shifts the byte `indices` past the edits, then splices back to front.
///
/// `shift` is the running byte delta of the edits already passed, so an index
/// that is not inside an edit always lands on the same byte the old
/// char-index version picked. The one case that can differ is an index
/// strictly *inside* a replaced leading marker (a selection end inside `## `
/// or `- `): the old code used `edit.start + inserted` from the pre-edit
/// coordinates and lost the shift of every earlier line, which put the caret
/// in the middle of a previous line. Anchoring on the edit's new start keeps
/// the caret on the line it belongs to; the differential test in
/// `tests/format_equiv.rs` pins which ends are compared exactly.
fn apply_edits(text: &mut String, mut edits: Vec<Edit>, indices: &[usize]) -> Vec<usize> {
    edits.sort_by_key(|edit| edit.start);

    let mut mapped = Vec::with_capacity(indices.len());
    for &index in indices {
        let mut caret = index;
        let mut shift = 0isize;
        for edit in &edits {
            let inserted = edit.insert.len() as isize;
            let removed = (edit.end - edit.start) as isize;
            if index >= edit.end {
                shift += inserted - removed;
                caret = (index as isize + shift) as usize;
            } else if index > edit.start {
                caret = (edit.start as isize + shift + inserted) as usize;
                break;
            } else {
                break;
            }
        }
        mapped.push(caret);
    }

    for edit in edits.iter().rev() {
        text.replace_range(edit.start..edit.end, &edit.insert);
    }

    mapped
}

fn toggle_prefix(text: &mut String, from: usize, to: usize, prefix: &str) -> Range<usize> {
    let (start, end) = line_window(text, from, to);
    let starts = window_line_starts(text, start, end);

    let every_line_has_prefix = starts.iter().enumerate().all(|(index, &line_start)| {
        let line_end = starts.get(index + 1).copied().unwrap_or(end);
        line_text(text, line_start, line_end).starts_with(prefix)
    });

    let mut edits = Vec::with_capacity(starts.len());
    for &line_start in &starts {
        if every_line_has_prefix {
            edits.push(Edit {
                start: line_start,
                end: line_start + prefix.len(),
                insert: String::new(),
            });
        } else {
            edits.push(Edit {
                start: line_start,
                end: line_start,
                insert: prefix.to_owned(),
            });
        }
    }

    let mapped = apply_edits(text, edits, &[from, to]);
    mapped[0]..mapped[1].max(mapped[0])
}

fn toggle_heading(text: &mut String, from: usize, to: usize) -> Range<usize> {
    let (start, end) = line_window(text, from, to);
    let starts = window_line_starts(text, start, end);
    let level = 2usize;
    let marker = "#".repeat(level);

    let mut edits = Vec::with_capacity(starts.len());
    for (index, &line_start) in starts.iter().enumerate() {
        let line_end = starts.get(index + 1).copied().unwrap_or(end);
        let line = line_text(text, line_start, line_end);
        // `'#'` is ASCII, so counting bytes and chars is the same; whitespace
        // is not (U+00A0 is two bytes), so the byte length is summed per char
        // to keep the stripped range identical to the char-index version.
        let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
        let mut head = hashes;
        for ch in line[hashes..].chars() {
            if !ch.is_whitespace() {
                break;
            }
            head += ch.len_utf8();
        }
        let spaces = head - hashes;
        let is_heading = (1..=6).contains(&hashes) && spaces > 0;

        if is_heading && hashes == level {
            edits.push(Edit {
                start: line_start,
                end: line_start + head,
                insert: String::new(),
            });
        } else if is_heading {
            edits.push(Edit {
                start: line_start,
                end: line_start + head,
                insert: format!("{marker} "),
            });
        } else {
            edits.push(Edit {
                start: line_start,
                end: line_start,
                insert: format!("{marker} "),
            });
        }
    }

    let mapped = apply_edits(text, edits, &[from, to]);
    mapped[0]..mapped[1].max(mapped[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(from: usize, to: usize) -> Range<usize> {
        from..to
    }

    #[test]
    fn wraps_selection() {
        let mut text = "hello world".to_owned();
        let range = apply(&mut text, sel(6, 11), FormatAction::Bold);
        assert_eq!(text, "hello **world**");
        assert_eq!(range, 15..15);
    }

    #[test]
    fn wraps_empty_selection_at_caret() {
        let mut text = "hello".to_owned();
        let range = apply(&mut text, sel(5, 5), FormatAction::Italic);
        assert_eq!(text, "hello**");
        assert_eq!(range, 6..6);
    }

    #[test]
    fn inserts_link_and_selects_placeholder() {
        let mut text = "see docs".to_owned();
        let range = apply(&mut text, sel(4, 8), FormatAction::Link);
        assert_eq!(text, "see [docs](url)");
        assert_eq!(range, 11..14);
    }

    #[test]
    fn toggles_list_on_selected_lines() {
        let mut text = "one\ntwo\nthree".to_owned();
        apply(&mut text, sel(0, 7), FormatAction::List);
        assert_eq!(text, "- one\n- two\nthree");

        apply(&mut text, sel(0, 11), FormatAction::List);
        assert_eq!(text, "one\ntwo\nthree");
    }

    #[test]
    fn toggles_quote_on_caret_line() {
        let mut text = "alpha\nbeta".to_owned();
        apply(&mut text, sel(8, 8), FormatAction::Quote);
        assert_eq!(text, "alpha\n> beta");

        apply(&mut text, sel(10, 10), FormatAction::Quote);
        assert_eq!(text, "alpha\nbeta");
    }

    #[test]
    fn switches_heading_level() {
        let mut text = "# Title\nbody".to_owned();
        apply(&mut text, sel(0, 0), FormatAction::Heading);
        assert_eq!(text, "## Title\nbody");

        apply(&mut text, sel(0, 0), FormatAction::Heading);
        assert_eq!(text, "Title\nbody");
    }

    #[test]
    fn inserts_code_block() {
        let mut text = "code".to_owned();
        apply(&mut text, sel(0, 4), FormatAction::CodeBlock);
        assert_eq!(text, "```\ncode\n```");
    }

    #[test]
    fn inserts_rule_on_its_own_line() {
        let mut text = "text".to_owned();
        apply(&mut text, sel(4, 4), FormatAction::Rule);
        assert_eq!(text, "text\n---\n");
    }

    #[test]
    fn ignores_the_empty_line_after_a_trailing_newline() {
        // Selecting to the end used to leave a stray bullet on the empty line.
        let mut text = "one\n".to_owned();
        apply(&mut text, sel(0, 4), FormatAction::List);
        assert_eq!(text, "- one\n");

        let mut text = "# one\n".to_owned();
        apply(&mut text, sel(0, 6), FormatAction::Heading);
        assert_eq!(text, "## one\n");
    }

    #[test]
    fn keeps_crlf_line_endings() {
        let mut text = "one\r\ntwo\r\n".to_owned();
        apply(&mut text, sel(0, 10), FormatAction::List);
        assert_eq!(text, "- one\r\n- two\r\n");

        apply(&mut text, sel(0, 14), FormatAction::List);
        assert_eq!(text, "one\r\ntwo\r\n");
    }

    #[test]
    fn keeps_byte_ranges_valid_for_cyrillic() {
        let mut text = "привет мир".to_owned();
        // «мир» starts at byte 13 in UTF-8.
        let range = apply(&mut text, sel(13, 19), FormatAction::Bold);
        assert_eq!(text, "привет **мир**");
        assert_eq!(&text[range], "");
    }

    // --- line_window / window_line_starts ------------------------------
    //
    // The tests above pin the formatting semantics; these pin the helper that
    // replaced the whole-document char-index pass. A big note is built once so
    // an accidental full scan would at least show up as a slow test.

    /// `lines` numbered Cyrillic lines, each `строка NNN — текст\n`.
    fn big_note(lines: usize) -> String {
        let mut note = String::with_capacity(lines * 32);
        for index in 0..lines {
            note.push_str(&format!("строка {index:03} — текст\n"));
        }
        note
    }

    #[test]
    fn window_covers_the_line_in_the_middle_of_a_big_note() {
        let note = big_note(4000);
        // The byte in the middle of the note, snapped to a char boundary the
        // way a real `selected_range` always is.
        let mut middle = note.len() / 2;
        while !note.is_char_boundary(middle) {
            middle += 1;
        }
        let (start, end) = line_window(&note, middle, middle);
        assert!(start <= middle && middle < end);
        assert_eq!(note.as_bytes()[start - 1], b'\n');
        assert_eq!(note.as_bytes()[end - 1], b'\n');
        // Exactly one line, and it is the line that holds `middle`.
        assert_eq!(window_line_starts(&note, start, end), vec![start]);
        let expected_start = note[..middle].rfind('\n').map_or(0, |at| at + 1);
        let expected_end = middle + note[middle..].find('\n').unwrap();
        assert_eq!(
            line_text(&note, start, end),
            &note[expected_start..expected_end]
        );

        // And the action touches that line only: byte-identical before/after
        // around the selection.
        let mut text = note.clone();
        apply(&mut text, sel(middle, middle), FormatAction::List);
        assert_eq!(&text[..start], &note[..start]);
        assert_eq!(text[start..].strip_prefix("- "), Some(&note[start..]));
    }

    #[test]
    fn window_at_offset_zero_starts_at_zero() {
        let note = big_note(4000);
        let end = note.find('\n').unwrap() + 1;
        assert_eq!(line_window(&note, 0, 0), (0, end));
        assert_eq!(window_line_starts(&note, 0, end), vec![0]);
        assert_eq!(line_text(&note, 0, end), "строка 000 — текст");
    }

    #[test]
    fn window_at_eof_without_trailing_newline() {
        let text = "one\ntwo";
        let (start, end) = line_window(text, text.len(), text.len());
        assert_eq!((start, end), (4, 7));
        assert_eq!(window_line_starts(text, start, end), vec![4]);
        assert_eq!(line_text(text, start, end), "two");
    }

    #[test]
    fn window_at_eof_after_trailing_newline_is_the_empty_line() {
        // The caret sits on the empty line the trailing newline opens; a list
        // toggle there writes `- ` at the very end (pre-existing behaviour).
        let mut text = "one\n".to_owned();
        let (start, end) = line_window(&text, 4, 4);
        assert_eq!((start, end), (4, 4));
        assert_eq!(window_line_starts(&text, 4, 4), vec![4]);
        assert_eq!(line_text(&text, 4, 4), "");
        let range = apply(&mut text, sel(4, 4), FormatAction::List);
        assert_eq!(text, "one\n- ");
        assert_eq!(range, 6..6);
    }

    #[test]
    fn window_spanning_several_lines() {
        let note = big_note(10);
        let ends: Vec<usize> = note
            .match_indices('\n')
            .map(|(at, _)| at + 1)
            .take(3)
            .collect();
        // Selection starts inside line 0 and ends inside line 2; both ends on
        // char boundaries, as a real selection is.
        let mut from = 6;
        while !note.is_char_boundary(from) {
            from += 1;
        }
        let mut to = ends[2] - 3;
        while !note.is_char_boundary(to) {
            to -= 1;
        }
        let (start, end) = line_window(&note, from, to);
        assert_eq!((start, end), (0, ends[2]));
        assert_eq!(
            window_line_starts(&note, start, end).len(),
            3,
            "lines 0..=2 must be found"
        );

        let mut text = note.clone();
        apply(&mut text, sel(from, to), FormatAction::List);
        // Three insertions of `- ` in front of the window's three lines.
        assert_eq!(
            &text[..ends[2] + 6],
            "- строка 000 — текст\n- строка 001 — текст\n- строка 002 — текст\n"
        );
        assert_eq!(&text[ends[2] + 6..], &note[ends[2]..]);
    }

    #[test]
    fn window_inside_a_cyrillic_line_keeps_byte_offsets() {
        let text = "первая\nвторая строка\nтретья\n";
        let line = text.find("вторая").unwrap();
        assert_eq!(line, 13, "«первая\n» is 13 bytes");
        let (start, end) = line_window(text, line, line);
        assert_eq!(start, line);
        assert_eq!(end, text.find("\nтретья").unwrap() + 1);
        assert_eq!(line_text(text, start, end), "вторая строка");

        // A selection inside the Cyrillic line: the returned range must still
        // be a valid byte range over the new text (it used to be char indices
        // converted back through a full document scan).
        let mut text = text.to_owned();
        let from = line + 4; // start of «о» in «вторая», a char boundary
        let range = apply(&mut text, sel(from, from + 4), FormatAction::Bold);
        assert_eq!(text, "первая\nвт**ор**ая строка\nтретья\n");
        assert_eq!(&text[range.clone()], "");
        assert!(text.is_char_boundary(range.start));
        assert!(text.is_char_boundary(range.end));
    }

    #[test]
    fn window_ignores_the_next_line_when_the_selection_ends_on_a_newline() {
        let text = "one\ntwo\nthree\n";
        // 0..4 covers "one\n": the trailing newline closes line 0.
        assert_eq!(line_window(text, 0, 4), (0, 4));
        assert_eq!(window_line_starts(text, 0, 4), vec![0]);
    }

    #[test]
    fn strikethrough_and_highlight_wrap_selection_and_caret() {
        let mut text = "привет мир".to_owned();
        let start = text.find("мир").unwrap();
        let range = apply(
            &mut text,
            sel(start, start + "мир".len()),
            FormatAction::Strikethrough,
        );
        assert_eq!(text, "привет ~~мир~~");
        assert_eq!(&text[range], "");

        let mut text = "hello".to_owned();
        let range = apply(&mut text, sel(5, 5), FormatAction::Highlight);
        assert_eq!(text, "hello====");
        assert_eq!(range, 7..7);
    }

    #[test]
    fn task_list_toggles_checkbox_prefix() {
        let mut text = "один\nдва".to_owned();
        let len = text.len();
        apply(&mut text, sel(0, len), FormatAction::TaskList);
        assert_eq!(text, "- [ ] один\n- [ ] два");
        let len = text.len();
        apply(&mut text, sel(0, len), FormatAction::TaskList);
        assert_eq!(text, "один\nдва");
    }

    #[test]
    fn wikilink_inserts_placeholder_or_wraps_selection() {
        let mut text = "см. ".to_owned();
        let end = text.len();
        let range = apply(&mut text, sel(end, end), FormatAction::Wikilink);
        assert_eq!(text, "см. [[заметка]]");
        assert_eq!(&text[range], "заметка");

        let mut text = "документ".to_owned();
        let len = text.len();
        let range = apply(&mut text, sel(0, len), FormatAction::Wikilink);
        assert_eq!(text, "[[документ]]");
        assert_eq!(range, text.len()..text.len());
    }

    #[test]
    fn callout_inserts_block_or_wraps_lines() {
        let mut text = "текст".to_owned();
        let end = text.len();
        let range = apply(&mut text, sel(end, end), FormatAction::Callout);
        assert_eq!(text, "текст\n> [!NOTE]\n> ");
        assert_eq!(range, text.len()..text.len());

        let mut text = "раз\nдва".to_owned();
        let len = text.len();
        let range = apply(&mut text, sel(0, len), FormatAction::Callout);
        assert_eq!(text, "> [!NOTE]\n> раз\n> два");
        assert_eq!(range, text.len()..text.len());
    }

    #[test]
    fn table_inserts_template_and_selects_first_header() {
        let mut text = "вступление".to_owned();
        let end = text.len();
        let range = apply(&mut text, sel(end, end), FormatAction::Table);
        assert_eq!(
            text,
            "вступление\n| Заголовок 1 | Заголовок 2 |\n| --- | --- |\n| Ячейка 1 | Ячейка 2 |\n"
        );
        assert_eq!(&text[range], "Заголовок 1");
    }

    #[test]
    fn math_uses_inline_for_single_line_selection_and_block_otherwise() {
        let mut text = "E = mc^2".to_owned();
        let len = text.len();
        let range = apply(&mut text, sel(0, len), FormatAction::Math);
        assert_eq!(text, "$E = mc^2$");
        assert_eq!(range, text.len()..text.len());

        let mut text = "a\nb".to_owned();
        let len = text.len();
        let range = apply(&mut text, sel(0, len), FormatAction::Math);
        assert_eq!(text, "$$\na\nb\n$$");
        assert_eq!(range, text.len()..text.len());

        let mut text = String::new();
        let range = apply(&mut text, sel(0, 0), FormatAction::Math);
        assert_eq!(text, "$$\n\n$$");
        assert_eq!(range, 3..3);
    }
}
