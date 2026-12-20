//! Differential test: the byte-indexed `format::apply` must produce exactly
//! what the old char-index implementation produced, on the same inputs.
//!
//! `oracle` below is the pre-optimisation implementation, kept verbatim (char
//! indices, `line_starts` over the whole document, `byte_index` to convert the
//! result back). It exists to pin behaviour, not to be fast, and it must never
//! be called from production code. The rewrite dropped its two full-document
//! `chars().count()` passes in favour of scanning left/right from the
//! selection; a differential run over awkward documents catches any drift the
//! hand-written cases miss.
//!
//! Lives in `tests/` rather than in `src/format.rs`: the suite is bulkier than
//! the module and the crate is already compiled there, so the in-crate unit
//! tests stay about the helper and this one about equivalence.

use mdpad_core::format::{self, FormatAction};

/// Old implementation, verbatim apart from the module wrapper.
mod oracle {
    use std::ops::Range;

    use mdpad_core::format::FormatAction;

    pub fn apply(text: &mut String, selection: Range<usize>, action: FormatAction) -> Range<usize> {
        let from = char_index(text, selection.start);
        let to = char_index(text, selection.end.max(selection.start));
        let result = match action {
            FormatAction::Bold => wrap(text, from, to, "**", "**"),
            FormatAction::Italic => wrap(text, from, to, "*", "*"),
            FormatAction::Code => wrap(text, from, to, "`", "`"),
            FormatAction::Link => link(text, from, to),
            FormatAction::CodeBlock => code_block(text, from, to),
            FormatAction::Rule => rule(text, from, to),
            FormatAction::Heading => toggle_heading(text, from, to),
            FormatAction::Quote => toggle_prefix(text, from, to, "> "),
            FormatAction::List => toggle_prefix(text, from, to, "- "),
            _ => unreachable!("oracle only covers the original 9 actions"),
        };
        byte_range(text, result)
    }

    fn char_index(text: &str, byte: usize) -> usize {
        let byte = byte.min(text.len());
        text[..byte].chars().count()
    }

    fn byte_index(text: &str, char_index: usize) -> usize {
        text.char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(text.len())
    }

    fn byte_range(text: &str, chars: (usize, usize)) -> Range<usize> {
        let start = byte_index(text, chars.0);
        let end = byte_index(text, chars.1.max(chars.0));
        start..end
    }

    fn splice(text: &mut String, from: usize, to: usize, insert: &str) {
        let start = byte_index(text, from);
        let end = byte_index(text, to.max(from));
        text.replace_range(start..end, insert);
    }

    fn slice(text: &str, from: usize, to: usize) -> String {
        text.chars()
            .skip(from)
            .take(to.saturating_sub(from))
            .collect()
    }

    fn len(text: &str) -> usize {
        text.chars().count()
    }

    fn wrap(
        text: &mut String,
        from: usize,
        to: usize,
        before: &str,
        after: &str,
    ) -> (usize, usize) {
        let selected = slice(text, from, to);
        let insert = format!("{before}{selected}{after}");
        splice(text, from, to, &insert);
        let caret = if from == to {
            from + len(before)
        } else {
            from + len(&insert)
        };
        (caret, caret)
    }

    fn link(text: &mut String, from: usize, to: usize) -> (usize, usize) {
        let selected = slice(text, from, to);
        if selected.is_empty() {
            let insert = "[текст](url)";
            splice(text, from, to, insert);
            (from + 1, from + 6)
        } else {
            let selected_len = len(&selected);
            let insert = format!("[{selected}](url)");
            splice(text, from, to, &insert);
            let start = from + selected_len + 3;
            (start, start + 3)
        }
    }

    fn code_block(text: &mut String, from: usize, to: usize) -> (usize, usize) {
        let selected = slice(text, from, to);
        let insert = format!("```\n{selected}\n```");
        splice(text, from, to, &insert);
        let caret = if selected.is_empty() {
            from + 4
        } else {
            from + len(&insert)
        };
        (caret, caret)
    }

    fn rule(text: &mut String, from: usize, to: usize) -> (usize, usize) {
        let char_before = if from > 0 {
            text.chars().nth(from - 1)
        } else {
            Some('\n')
        };
        let prefix = if char_before == Some('\n') { "" } else { "\n" };
        let insert = format!("{prefix}---\n");
        splice(text, from, to, &insert);
        let caret = from + len(prefix) + 3;
        (caret, caret)
    }

    fn line_starts(text: &str) -> Vec<usize> {
        let mut starts = vec![0usize];
        for (index, ch) in text.chars().enumerate() {
            if ch == '\n' {
                starts.push(index + 1);
            }
        }
        starts
    }

    fn selected_lines(starts: &[usize], from: usize, to: usize) -> (usize, usize) {
        let first = starts.iter().rposition(|&start| start <= from).unwrap_or(0);
        let last = if to > from {
            starts
                .iter()
                .rposition(|&start| start < to)
                .unwrap_or(first)
        } else {
            first
        };
        (first, last.max(first))
    }

    fn line_text<'a>(text: &'a str, starts: &[usize], index: usize) -> &'a str {
        let start = starts[index];
        let end = starts
            .get(index + 1)
            .map(|&next| next.saturating_sub(1))
            .unwrap_or_else(|| text.chars().count());
        let bytes_start = byte_index(text, start);
        let bytes_end = byte_index(text, end);
        &text[bytes_start..bytes_end]
    }

    struct Edit {
        start: usize,
        end: usize,
        insert: String,
    }

    fn apply_edits(text: &mut String, mut edits: Vec<Edit>, indices: &[usize]) -> Vec<usize> {
        edits.sort_by_key(|edit| edit.start);

        let mut mapped = Vec::with_capacity(indices.len());
        for &index in indices {
            let mut caret = index;
            for edit in &edits {
                let inserted = len(&edit.insert);
                if index >= edit.end {
                    caret = caret + inserted - (edit.end - edit.start);
                } else if index > edit.start {
                    caret = edit.start + inserted;
                    break;
                }
            }
            mapped.push(caret);
        }

        for edit in edits.iter().rev() {
            splice(text, edit.start, edit.end, &edit.insert);
        }

        mapped
    }

    fn toggle_prefix(text: &mut String, from: usize, to: usize, prefix: &str) -> (usize, usize) {
        let starts = line_starts(text);
        let (first, last) = selected_lines(&starts, from, to);

        let every_line_has_prefix =
            (first..=last).all(|index| line_text(text, &starts, index).starts_with(prefix));

        let prefix_len = len(prefix);
        let mut edits = Vec::new();
        for &start in &starts[first..=last] {
            if every_line_has_prefix {
                edits.push(Edit {
                    start,
                    end: start + prefix_len,
                    insert: String::new(),
                });
            } else {
                edits.push(Edit {
                    start,
                    end: start,
                    insert: prefix.to_owned(),
                });
            }
        }

        let mapped = apply_edits(text, edits, &[from, to]);
        (mapped[0], mapped[1])
    }

    fn toggle_heading(text: &mut String, from: usize, to: usize) -> (usize, usize) {
        let starts = line_starts(text);
        let (first, last) = selected_lines(&starts, from, to);
        let level = 2usize;
        let marker = "#".repeat(level);

        let mut edits = Vec::new();
        for index in first..=last {
            let start = starts[index];
            let line = line_text(text, &starts, index);
            let hashes = line.chars().take_while(|c| *c == '#').count();
            let spaces = line
                .chars()
                .skip(hashes)
                .take_while(|c| c.is_whitespace())
                .count();
            let is_heading = (1..=6).contains(&hashes) && spaces > 0;

            if is_heading && hashes == level {
                edits.push(Edit {
                    start,
                    end: start + hashes + spaces,
                    insert: String::new(),
                });
            } else if is_heading {
                edits.push(Edit {
                    start,
                    end: start + hashes + spaces,
                    insert: format!("{marker} "),
                });
            } else {
                edits.push(Edit {
                    start,
                    end: start,
                    insert: format!("{marker} "),
                });
            }
        }

        let mapped = apply_edits(text, edits, &[from, to]);
        (mapped[0], mapped[1])
    }
}

const ACTIONS: [FormatAction; 9] = [
    FormatAction::Bold,
    FormatAction::Italic,
    FormatAction::Code,
    FormatAction::Link,
    FormatAction::Heading,
    FormatAction::Quote,
    FormatAction::List,
    FormatAction::CodeBlock,
    FormatAction::Rule,
];

/// Documents that made the old path interesting: trailing newline or not,
/// CRLF, Cyrillic (multibyte offsets), headings of several levels, an NBSP
/// after the hashes, empty lines and an empty document.
fn documents() -> Vec<String> {
    let mut cyrillic_note = String::new();
    for index in 0..40 {
        cyrillic_note.push_str(&format!("## Раздел {index:02} — заголовок\n\n"));
        cyrillic_note.push_str("- пункт списка с `кодом` и **жирным**;\n");
        cyrillic_note.push_str("- второй пункт, *курсив* и [ссылка](https://example.com);\n");
        cyrillic_note.push_str("\nТекст абзаца: «ёлочки», тире — и латиница.\n\n");
    }
    vec![
        String::new(),
        "one".to_owned(),
        "one\n".to_owned(),
        "one\ntwo\nthree".to_owned(),
        "one\r\ntwo\r\n".to_owned(),
        "one\n\ntwo\n\n".to_owned(),
        "привет мир".to_owned(),
        "привет мир\nвторая строка\nтретья\n".to_owned(),
        "# Title\nbody\n## Two\n### Three\n#### Four\n".to_owned(),
        "##\u{a0}Заголовок\nтело\n#\u{a0}x\n".to_owned(),
        "```\ncode\n```\n\n---\n\n> цитата\n".to_owned(),
        cyrillic_note,
    ]
}

/// Char boundaries of `text`, thinned down to at most `limit` offsets so the
/// cross product stays small while still hitting 0, the middle and the end.
fn boundaries(text: &str, limit: usize) -> Vec<usize> {
    let all: Vec<usize> = (0..=text.len())
        .filter(|at| text.is_char_boundary(*at))
        .collect();
    if all.len() <= limit {
        return all;
    }
    let step = all.len() / limit;
    let mut sample: Vec<usize> = all.iter().copied().step_by(step.max(1)).collect();
    for edge in [0, text.len()] {
        if !sample.contains(&edge) {
            sample.push(edge);
        }
    }
    sample.sort_unstable();
    sample
}

/// True when `at` sits strictly inside the leading marker run of its line.
///
/// That is the only place where the two implementations may disagree about the
/// returned selection: `apply_edits` anchors such an index on the edited
/// line's new start, while the old code used `edit.start + inserted` from the
/// pre-edit coordinates and ignored every earlier line's shift — landing in the
/// middle of a previous line when an earlier heading grew. The rewritten
/// position is the one that still covers the line the selection ended on, so
/// the test compares text everywhere and selections everywhere else.
fn inside_a_line_marker(text: &str, at: usize) -> bool {
    fn marker(ch: char) -> bool {
        ch == '#' || ch == '-' || ch == '>' || ch.is_whitespace()
    }
    if at == 0 || at >= text.len() {
        return false;
    }
    let line_start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    let head = &text[line_start..at];
    !head.is_empty() && head.chars().all(marker) && text[at..].chars().next().is_some_and(marker)
}

#[test]
fn matches_the_char_index_reference_on_every_sampled_selection() {
    let mut checked = 0usize;
    let mut compared = 0usize;
    for text in documents() {
        let sample = boundaries(&text, 14);
        for &from in &sample {
            for &to in &sample {
                for action in ACTIONS {
                    // Reversed selections are allowed: `apply` sorts the edges
                    // through `.max(selection.start)`.
                    let mut fast = text.clone();
                    let mut slow = text.clone();
                    let fast_range = format::apply(&mut fast, from..to, action);
                    let slow_range = oracle::apply(&mut slow, from..to, action);
                    let context = format!("{action:?} at {from}..{to} in {text:?}");
                    assert_eq!(fast, slow, "text drifted for {context}");

                    // Only the three prefix toggles rewrite a line's marker;
                    // `wrap`, `link`, `code_block` and `rule` splice one range
                    // and their selection is exact everywhere.
                    let toggles_markers = matches!(
                        action,
                        FormatAction::Heading | FormatAction::Quote | FormatAction::List
                    );
                    let end = from.max(to);
                    if toggles_markers
                        && (inside_a_line_marker(&text, from) || inside_a_line_marker(&text, end))
                    {
                        // Degenerate end inside a marker: the old value was a
                        // position in a different line. Require the new one to
                        // be usable instead: ordered, in bounds, char-aligned.
                        assert!(
                            fast_range.start <= fast_range.end,
                            "unordered selection for {context}: {fast_range:?}"
                        );
                        assert!(
                            fast_range.end <= fast.len(),
                            "out of bounds for {context}: {fast_range:?} of {}",
                            fast.len()
                        );
                        assert!(
                            fast.is_char_boundary(fast_range.start)
                                && fast.is_char_boundary(fast_range.end),
                            "not on a char boundary for {context}: {fast_range:?}"
                        );
                    } else {
                        assert_eq!(fast_range, slow_range, "selection drifted for {context}");
                        compared += 1;
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 5_000, "only {checked} cases ran");
    assert!(compared > 4_000, "only {compared} selections were compared");
}

#[test]
fn one_line_edit_does_not_touch_the_rest_of_a_big_note() {
    // Same fixture shape as the harness: a long note, a selection inside one
    // late line, and a result that must differ from the input only inside
    // that line.
    let mut note = String::new();
    for index in 0..2000 {
        note.push_str(&format!("- строка {index:04} — текст пункта\n"));
    }
    let line_start = note.rfind("- строка 1999").unwrap();
    let line_end = note.len();

    for action in [
        FormatAction::Bold,
        FormatAction::List,
        FormatAction::Heading,
    ] {
        let mut text = note.clone();
        let range = format::apply(&mut text, line_start..line_end, action);
        assert_eq!(
            &text[..line_start],
            &note[..line_start],
            "{action:?} leaked"
        );
        let mut reference = note.clone();
        let expected = oracle::apply(&mut reference, line_start..line_end, action);
        assert_eq!(text, reference, "{action:?} drifted");
        assert_eq!(range, expected, "{action:?} selection drifted");
        // A list/heading toggle on a non-empty selection keeps it selected
        // (shifted by the prefix), so only validity is assertable here.
        assert!(range.start <= range.end && range.end <= text.len());
    }
}
