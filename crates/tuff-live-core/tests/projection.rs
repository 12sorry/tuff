//! Pure-Rust unit tests for `TextBuffer`, `DocumentSyntax`, and `LineProjection`.

use tuff_live_core::{
    project_line, Bias, DocumentSyntax, LineKind, ProjectionContext, RevealPolicy, TextBuffer,
};

fn proj(
    text: &str,
    line_ix: usize,
    sel: std::ops::Range<usize>,
    policy: RevealPolicy,
    focused: bool,
    heading_marks: bool,
    mono_tasks: bool,
) -> tuff_live_core::LineProjection {
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    let ctx = ProjectionContext {
        selection: &sel,
        focused_ever: focused,
        composing: false,
        search_matches: &[],
        policy,
        heading_marks,
        mono_task_markers: mono_tasks,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    project_line(&buf, &syn, line_ix, &ctx)
}

#[test]
fn utf8_and_utf16_round_trip_with_cyrillic_and_emoji() {
    let buf = TextBuffer::new("Привет 🚀 мир\nвторая строка");
    assert_eq!(buf.line_count(), 2);
    assert_eq!(buf.line_text(0), "Привет 🚀 мир");
    assert_eq!(buf.line_text(1), "вторая строка");

    for (byte, _) in buf.as_str().char_indices() {
        let u16 = buf.offset_to_utf16(byte);
        assert_eq!(buf.utf16_to_offset(u16), byte);
    }
    assert_eq!(
        buf.utf16_to_offset(buf.offset_to_utf16(buf.len())),
        buf.len()
    );
}

#[test]
fn heading_hides_hashes_when_configured_and_keeps_bare_hash_line_as_body() {
    let text = "## Заголовок\n###\nbody";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);

    assert!(matches!(
        syn.lines[0].kind,
        LineKind::Heading { level: 2, .. }
    ));
    assert_eq!(syn.lines[1].kind, LineKind::Body);

    let hidden = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, true);
    assert_eq!(hidden.visual_text, "Заголовок");

    let dimmed = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, true, true);
    assert_eq!(dimmed.visual_text, "## Заголовок");
    assert!(dimmed.styled_spans[0].style.muted_marker);

    // Focusing cursor on line 0 reveals markers even when heading_marks = false.
    let active = proj(text, 0, 3..3, RevealPolicy::PerSpan, true, false, true);
    assert_eq!(active.visual_text, "## Заголовок");
    assert!(active.styled_spans[0].style.muted_marker);
}

#[test]
fn per_span_vs_per_line_reveal_for_emphasis() {
    let text = "Текст **жирный** и *курсив*";
    let bold_pos = text.find("жир").unwrap();

    // Read-until-focus: focused=false hides both even though cursor is at 0.
    let cold = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(cold.visual_text, "Текст жирный и курсив");

    // PerSpan: touching **жирный** reveals only **, leaving *курсив* rendered.
    let per_span = proj(
        text,
        0,
        bold_pos..bold_pos,
        RevealPolicy::PerSpan,
        true,
        false,
        false,
    );
    assert_eq!(per_span.visual_text, "Текст **жирный** и курсив");

    // PerLine: touching **жирный** reveals both ** and * on the active line.
    let per_line = proj(
        text,
        0,
        bold_pos..bold_pos,
        RevealPolicy::PerLine,
        true,
        false,
        false,
    );
    assert_eq!(per_line.visual_text, "Текст **жирный** и *курсив*");

    // AlwaysRaw: reveals everything even unfocused.
    let raw = proj(text, 0, 0..0, RevealPolicy::AlwaysRaw, false, false, false);
    assert_eq!(raw.visual_text, text);
}

#[test]
fn per_line_reveals_links_wikilinks_and_highlights_on_active_line() {
    let text = "См. [ссылка](https://example.com) и [[Wiki|Алиас]] и ==важно==";

    // Caret at byte 0 does not touch any inline span.
    let per_span = proj(text, 0, 0..0, RevealPolicy::PerSpan, true, false, false);
    assert_eq!(per_span.visual_text, "См. ссылка и Алиас и важно");

    let per_line = proj(text, 0, 0..0, RevealPolicy::PerLine, true, false, false);
    assert_eq!(per_line.visual_text, text);
}

#[test]
fn links_balanced_parens_unclosed_and_ref_definitions() {
    let text = "[Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))\n[broken](https://example.com\n[ref]: https://example.com";
    let p_ok = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p_ok.visual_text, "Rust");
    assert_eq!(p_ok.link_ranges.len(), 1);
    assert_eq!(
        p_ok.link_ranges[0].1,
        "https://en.wikipedia.org/wiki/Rust_(programming_language)"
    );

    let p_broken = proj(text, 1, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p_broken.visual_text, "[broken](https://example.com");
    assert!(p_broken.link_ranges.is_empty());

    let p_ref = proj(text, 2, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p_ref.visual_text, "[ref]: https://example.com");
    assert!(p_ref.link_ranges.is_empty());
}

#[test]
fn wikilinks_highlight_strike_code_and_escape() {
    let text = "[[Note|Алиас]] ==важно== ~~старое~~ `**не_жирный**` \\*звезда";
    let p = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p.visual_text, "Алиас важно старое **не_жирный** *звезда");
    assert_eq!(p.link_ranges.len(), 1);
    assert_eq!(p.link_ranges[0].1, "Note");
}

#[test]
fn search_match_reveals_hidden_url_syntax() {
    let text = "Read [docs](https://secret.example/path) now";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    let url_start = text.find("secret").unwrap();
    let url_match = url_start..(url_start + 6);
    let ctx = ProjectionContext {
        selection: &(0..0),
        focused_ever: true,
        composing: false,
        search_matches: std::slice::from_ref(&url_match),
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    let p = project_line(&buf, &syn, 0, &ctx);
    assert_eq!(p.visual_text, text);
}

#[test]
fn composing_guard_keeps_active_line_revealed() {
    let text = "## Title **bold**";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    let ctx = ProjectionContext {
        selection: &(0..0),
        focused_ever: true,
        composing: true,
        search_matches: &[],
        policy: RevealPolicy::PerLine,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    let p = project_line(&buf, &syn, 0, &ctx);
    assert_eq!(p.visual_text, text);
}

#[test]
fn task_items_hide_list_marker_and_nested_quote_parses() {
    let text = "- [ ] задача\n- > вложенная цитата";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    assert!(matches!(
        syn.lines[0].kind,
        LineKind::TaskItem { checked: false, .. }
    ));
    assert!(matches!(
        syn.lines[1].kind,
        LineKind::Quote { depth: 1, .. }
    ));

    let task_glyph = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(task_glyph.visual_text, "☐ задача");
    assert_eq!(task_glyph.checkbox_doc_offset, Some(2));

    let task_mono = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, true);
    assert_eq!(task_mono.visual_text, "[ ] задача");
    assert_eq!(task_mono.checkbox_doc_offset, Some(2));

    let quote = proj(text, 1, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(quote.visual_text, "вложенная цитата");
}

#[test]
fn closed_code_fence_collapses_when_inactive_and_unclosed_fence_keeps_eof() {
    let closed = "```rust\nlet x = 1;\n```\nafter";
    let buf_c = TextBuffer::new(closed);
    let syn_c = DocumentSyntax::parse(&buf_c);
    let ctx_inactive = ProjectionContext {
        selection: &(closed.len()..closed.len()),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    let p_open = project_line(&buf_c, &syn_c, 0, &ctx_inactive);
    let p_body = project_line(&buf_c, &syn_c, 1, &ctx_inactive);
    let p_close = project_line(&buf_c, &syn_c, 2, &ctx_inactive);
    assert!(p_open.hide_entire_line);
    assert!(!p_body.hide_entire_line);
    assert!(p_close.hide_entire_line);
    let edge = p_body.code_block.as_ref().unwrap();
    assert!(edge.is_first_visible);
    assert!(edge.is_last_visible);
    assert_eq!(edge.lang_badge.as_deref(), Some("rust"));

    // Cursor inside block reveals fences and suppresses the badge.
    let inside = closed.find("let").unwrap();
    let ctx_active = ProjectionContext {
        selection: &(inside..inside),
        ..ctx_inactive
    };
    assert!(!project_line(&buf_c, &syn_c, 0, &ctx_active).hide_entire_line);
    assert!(!project_line(&buf_c, &syn_c, 2, &ctx_active).hide_entire_line);
    assert_eq!(
        project_line(&buf_c, &syn_c, 1, &ctx_active)
            .code_block
            .as_ref()
            .and_then(|e| e.lang_badge.as_deref()),
        None
    );

    // Unclosed fence at EOF never hides the opening line or code content.
    let unclosed = "```rust\nlet x = 1;\nlast line";
    let buf_u = TextBuffer::new(unclosed);
    let syn_u = DocumentSyntax::parse(&buf_u);
    let ctx_u = ProjectionContext {
        selection: &(0..0),
        focused_ever: false,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    assert!(!project_line(&buf_u, &syn_u, 0, &ctx_u).hide_entire_line);
    assert!(!project_line(&buf_u, &syn_u, 2, &ctx_u).hide_entire_line);
}

#[test]
fn doc_to_visual_and_visual_to_doc_round_trip_and_skip_hidden() {
    let text = "A **привет** B";
    let buf = TextBuffer::new(text);
    let p = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p.visual_text, "A привет B");

    let word_start = text.find("привет").unwrap();
    let word_mid = text.find("ривет").unwrap();
    let vis_word = p.doc_to_visual(word_start, Bias::Left);
    assert_eq!(vis_word, 2);
    // Inside the visible word, doc <-> visual round-trips exactly.
    let vis_mid = p.doc_to_visual(word_mid, Bias::Left);
    assert_eq!(p.visual_to_doc(vis_mid), word_mid);

    // Stepping right from after `A ` (byte 2, before `**`) skips hidden `**`.
    assert_eq!(p.next_visible_doc_pos(2, &buf), word_start);
    // Stepping left from `п` skips hidden `**` back to byte 2.
    assert_eq!(p.prev_visible_doc_pos(word_start, &buf), 2);
}

#[test]
fn display_math_blocks_collapse_with_widget_and_unclosed_stays_visible() {
    let text = "$$\na + b = c\n$$\n$$x^2$$\nafter";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    assert!(matches!(
        syn.lines[0].kind,
        LineKind::MathFence {
            is_closing: false,
            closed: true,
            ..
        }
    ));
    assert!(matches!(syn.lines[1].kind, LineKind::MathLine { .. }));
    assert!(matches!(
        syn.lines[2].kind,
        LineKind::MathFence {
            is_closing: true,
            closed: true,
            ..
        }
    ));
    assert!(matches!(syn.lines[3].kind, LineKind::MathSingleLine { .. }));

    let end = text.len();
    let ctx_widget = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: true,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    assert!(project_line(&buf, &syn, 0, &ctx_widget).hide_entire_line);
    assert!(project_line(&buf, &syn, 1, &ctx_widget).hide_entire_line);
    assert!(project_line(&buf, &syn, 2, &ctx_widget).hide_entire_line);
    assert!(project_line(&buf, &syn, 3, &ctx_widget).hide_entire_line);

    // Cursor inside block unfolds all lines of the block.
    let inside = text.find("a + b").unwrap();
    let ctx_active = ProjectionContext {
        selection: &(inside..inside),
        ..ctx_widget
    };
    assert!(!project_line(&buf, &syn, 0, &ctx_active).hide_entire_line);
    assert!(!project_line(&buf, &syn, 1, &ctx_active).hide_entire_line);
    assert!(!project_line(&buf, &syn, 2, &ctx_active).hide_entire_line);

    // Unclosed math fence at EOF stays visible even with widget enabled.
    let unclosed = "$$\nE = mc^2";
    let buf_u = TextBuffer::new(unclosed);
    let syn_u = DocumentSyntax::parse(&buf_u);
    let ctx_u = ProjectionContext {
        selection: &(0..0),
        focused_ever: false,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: true,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    assert!(!project_line(&buf_u, &syn_u, 0, &ctx_u).hide_entire_line);
    assert!(!project_line(&buf_u, &syn_u, 1, &ctx_u).hide_entire_line);
}

#[test]
fn inline_math_hides_dollars_and_leaves_currency_alone() {
    let text = "Formula $a + b$ costs $5 and $10";
    let p = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p.visual_text, "Formula a + b costs $5 and $10");
}

#[test]
fn standalone_images_collapse_with_widget_but_note_embeds_stay_visible() {
    let text = "![alt](pic.png)\n![[shot.png|320]]\n![[OtherNote]]\ntext";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    let end = text.len();
    let ctx = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: true,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    assert!(project_line(&buf, &syn, 0, &ctx).hide_entire_line);
    assert!(project_line(&buf, &syn, 1, &ctx).hide_entire_line);
    assert!(!project_line(&buf, &syn, 2, &ctx).hide_entire_line);

    // Cursor on line 0 reveals raw image markdown source.
    let ctx_active = ProjectionContext {
        selection: &(0..0),
        ..ctx
    };
    assert!(!project_line(&buf, &syn, 0, &ctx_active).hide_entire_line);
}

#[test]
fn widget_code_fence_collapses_entire_block_when_inactive() {
    let text = "```mermaid\ngraph LR\nA-->B\n```\nafter";
    let buf = TextBuffer::new(text);
    let syn = DocumentSyntax::parse(&buf);
    let end = text.len();
    let ctx = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: true,
        callout_labels: None,
    };
    for line in 0..4 {
        assert!(project_line(&buf, &syn, line, &ctx).hide_entire_line);
    }
    let inside = text.find("graph").unwrap();
    let ctx_active = ProjectionContext {
        selection: &(inside..inside),
        ..ctx
    };
    for line in 0..4 {
        assert!(!project_line(&buf, &syn, line, &ctx_active).hide_entire_line);
    }
}

#[test]
fn link_targets_and_consecutive_marker_hop() {
    let text = "See [docs](https://example.com) and [[Target|Alias]] and ***hi***";
    let buf = TextBuffer::new(text);
    let p = proj(text, 0, 0..0, RevealPolicy::PerSpan, false, false, false);
    assert_eq!(p.link_targets.len(), 2);
    assert_eq!(p.link_targets[0].url, "https://example.com");
    assert!(!p.link_targets[0].is_wikilink);
    assert_eq!(p.link_targets[1].url, "Target");
    assert!(p.link_targets[1].is_wikilink);

    let hi_start = text.find("hi").unwrap();
    let before_stars = text.find("***hi").unwrap();
    assert_eq!(p.next_visible_doc_pos(before_stars, &buf), hi_start);
    assert_eq!(p.prev_visible_doc_pos(hi_start, &buf), before_stars);
}

#[test]
fn gfm_table_parsing_alignment_collapse_and_reveal() {
    use tuff_live_core::{parse_table_cells, TableAlign};

    let row = r"| left \| esc | `a | b` | right |";
    let cells = parse_table_cells(row, 0);
    assert_eq!(cells.len(), 3);
    assert_eq!(&row[cells[0].clone()], r"left \| esc");
    assert_eq!(&row[cells[1].clone()], "`a | b`");
    assert_eq!(&row[cells[2].clone()], "right");

    let doc = "Intro\n| A | B | C |\n| :--- | :---: | ---: |\n| 1 | 2 | 3 |\nOutro";
    let buf = TextBuffer::new(doc);
    let syn = DocumentSyntax::parse(&buf);
    for r in 1..=3 {
        match &syn.lines[r].kind {
            LineKind::TableRow {
                block_lines,
                row_index,
                alignments,
            } => {
                assert_eq!(*block_lines, 1..4);
                assert_eq!(*row_index, r - 1);
                assert_eq!(
                    alignments,
                    &[TableAlign::Left, TableAlign::Center, TableAlign::Right]
                );
            }
            other => panic!("expected TableRow at line {r}, got {other:?}"),
        }
    }

    // Inactive table collapses all 3 lines.
    let end = doc.len();
    let ctx_inactive = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    for r in 1..=3 {
        assert!(project_line(&buf, &syn, r, &ctx_inactive).hide_entire_line);
    }

    // Active cursor inside table unfolds all rows.
    let inside = doc.find("| 1").unwrap();
    let ctx_active = ProjectionContext {
        selection: &(inside..inside),
        ..ctx_inactive
    };
    for r in 1..=3 {
        assert!(!project_line(&buf, &syn, r, &ctx_active).hide_entire_line);
    }

    // AlwaysRaw keeps table unfolded even when inactive.
    let ctx_raw = ProjectionContext {
        policy: RevealPolicy::AlwaysRaw,
        ..ctx_inactive
    };
    assert!(!project_line(&buf, &syn, 1, &ctx_raw).hide_entire_line);

    // Column mismatch rejects table.
    let bad = "| A | B |\n| --- | --- | --- |\n| 1 | 2 |";
    let bad_syn = DocumentSyntax::parse(&TextBuffer::new(bad));
    assert_eq!(bad_syn.lines[0].kind, LineKind::Body);
    assert_eq!(bad_syn.lines[1].kind, LineKind::Body);

    // Search match inside table unfolds all rows.
    let match_pos = doc.find("2").unwrap();
    let match_range = match_pos..(match_pos + 1);
    let ctx_search = ProjectionContext {
        search_matches: std::slice::from_ref(&match_range),
        ..ctx_inactive
    };
    assert!(!project_line(&buf, &syn, 1, &ctx_search).hide_entire_line);
}

#[test]
fn word_range_at_handles_cyrillic_latin_punct_and_empty_line() {
    let text = "Привет, world!\n\nend";
    let buf = TextBuffer::new(text);

    let cyr = buf.word_range_at(text.find("ив").unwrap());
    assert_eq!(buf.slice(cyr), "Привет");

    let lat = buf.word_range_at(text.find("orl").unwrap());
    assert_eq!(buf.slice(lat), "world");

    let punct = buf.word_range_at(text.find('!').unwrap());
    assert_eq!(buf.slice(punct), "!");

    let empty_pos = text.find("\n\n").unwrap() + 1;
    assert_eq!(buf.word_range_at(empty_pos), empty_pos..empty_pos);
}

#[test]
fn tokenize_code_line_is_utf8_safe_and_sorted() {
    use tuff_live_core::{tokenize_code_line, CodeTokenKind};

    let line = r#"let msg = "Привет 🌍"; // коммент 42"#;
    let tokens = tokenize_code_line("rust", line);
    assert!(!tokens.is_empty());

    let mut prev_end = 0usize;
    for tok in &tokens {
        assert!(tok.range.start >= prev_end);
        assert!(tok.range.end <= line.len());
        assert!(line.is_char_boundary(tok.range.start));
        assert!(line.is_char_boundary(tok.range.end));
        prev_end = tok.range.end;
    }
    assert_eq!(&line[tokens[0].range.clone()], "let");
    assert_eq!(tokens[0].kind, CodeTokenKind::Keyword);
    assert!(tokens.iter().any(|t| t.kind == CodeTokenKind::String));
    assert!(tokens.iter().any(|t| t.kind == CodeTokenKind::Comment));
}

#[test]
fn edit_history_groups_forces_undoes_redoes_and_clears() {
    use tuff_live_core::{EditHistory, HistorySnapshot};

    let snap = |text: &str, pos: usize| HistorySnapshot {
        text: text.to_owned(),
        selection: pos..pos,
        reversed: false,
    };

    let mut hist = EditHistory::new();
    assert!(hist.undo(snap("a", 1)).is_none());

    // Two unforced edits inside the grouping window coalesce onto the first snapshot.
    hist.record(snap("a", 1), false);
    hist.record(snap("ab", 2), false);
    assert_eq!(hist.undo(snap("abc", 3)), Some(snap("a", 1)));
    assert_eq!(hist.redo(snap("a", 1)), Some(snap("abc", 3)));

    // Forced edit always pushes a new snapshot and clears redo.
    hist.record(snap("abc", 3), true);
    assert!(hist.redo(snap("abcd", 4)).is_none());
    assert_eq!(hist.undo(snap("abcd", 4)), Some(snap("abc", 3)));
    assert_eq!(hist.undo(snap("abc", 3)), Some(snap("a", 1)));

    hist.record(snap("x", 1), true);
    hist.clear();
    assert!(hist.undo(snap("xy", 2)).is_none());
}

#[test]
fn editing_helpers_handle_lists_outdent_and_checkbox_toggle() {
    use tuff_live_core::{
        is_list_line, outdent_remove_len, smart_newline_edit, toggle_checkbox_edit,
    };

    // Unordered list continuation + empty-item exit.
    let buf = TextBuffer::new("- [ ] task\n  - nested\n- ");
    let syn = DocumentSyntax::parse(&buf);
    assert!(is_list_line(&syn, 0));
    assert!(is_list_line(&syn, 1));
    assert_eq!(
        smart_newline_edit(&buf, &syn, 10),
        Some((10..10, "\n- [ ] ".to_owned()))
    );
    assert_eq!(
        smart_newline_edit(&buf, &syn, buf.len()),
        Some((buf.line_range(2), String::new()))
    );

    // Ordered list increments number.
    let ord = TextBuffer::new("3. third");
    let ord_syn = DocumentSyntax::parse(&ord);
    assert_eq!(
        smart_newline_edit(&ord, &ord_syn, ord.len()),
        Some((8..8, "\n4. ".to_owned()))
    );

    // Outdent respects list (2 spaces), regular text (4 spaces), and tab (1 byte).
    let indent_buf = TextBuffer::new("    - item\n      plain\n\tindented");
    let indent_syn = DocumentSyntax::parse(&indent_buf);
    assert_eq!(outdent_remove_len(&indent_buf, &indent_syn, 0), 2);
    assert_eq!(outdent_remove_len(&indent_buf, &indent_syn, 1), 4);
    assert_eq!(outdent_remove_len(&indent_buf, &indent_syn, 2), 1);

    // Checkbox toggle computes single-byte edit without moving caret.
    assert_eq!(toggle_checkbox_edit(&buf, 2), Some((3..4, "x", true)));
    let checked = TextBuffer::new("- [x] done");
    assert_eq!(toggle_checkbox_edit(&checked, 2), Some((3..4, " ", false)));
    assert_eq!(toggle_checkbox_edit(&buf, 0), None);
}

#[test]
fn callouts_parse_render_icon_title_and_unfold_when_active() {
    use tuff_live_core::CalloutKind;

    let doc = "> [!TIP] Совет\n> Тело **callout**\n\n> [!WARNING]\n> Осторожно\n\nend";
    let buf = TextBuffer::new(doc);
    let syn = DocumentSyntax::parse(&buf);
    assert!(matches!(
        syn.lines[0].kind,
        LineKind::CalloutHeader {
            kind: CalloutKind::Tip,
            ..
        }
    ));
    assert!(matches!(
        syn.lines[1].kind,
        LineKind::CalloutBody {
            kind: CalloutKind::Tip,
            ..
        }
    ));
    assert!(matches!(
        syn.lines[3].kind,
        LineKind::CalloutHeader {
            kind: CalloutKind::Warning,
            title: None,
            ..
        }
    ));

    let end = doc.len();
    let ctx_inactive = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    let h1 = project_line(&buf, &syn, 0, &ctx_inactive);
    assert_eq!(h1.visual_text, "Совет");
    assert!(h1.callout.is_some());
    let h2 = project_line(&buf, &syn, 3, &ctx_inactive);
    assert_eq!(h2.visual_text, "WARNING");

    let ctx_ru = ProjectionContext {
        callout_labels: Some(CalloutKind::default_title_ru),
        ..ctx_inactive
    };
    assert_eq!(
        project_line(&buf, &syn, 3, &ctx_ru).visual_text,
        "ПРЕДУПРЕЖДЕНИЕ"
    );

    let ctx_active = ProjectionContext {
        selection: &(2..2),
        ..ctx_inactive
    };
    assert_eq!(
        project_line(&buf, &syn, 0, &ctx_active).visual_text,
        "> [!TIP] Совет"
    );
}

#[test]
fn html_svg_collapses_when_closed_and_protects_unclosed_eof() {
    let closed =
        "<svg width=\"40\" height=\"20\">\n  <rect width=\"40\" height=\"20\"/>\n</svg>\nafter";
    let buf = TextBuffer::new(closed);
    let syn = DocumentSyntax::parse(&buf);
    for r in 0..3 {
        assert!(matches!(
            syn.lines[r].kind,
            LineKind::HtmlSvg { closed: true, .. }
        ));
    }

    let end = closed.len();
    let ctx = ProjectionContext {
        selection: &(end..end),
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: false,
        mono_task_markers: false,
        has_image_widget: true,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    for r in 0..3 {
        assert!(project_line(&buf, &syn, r, &ctx).hide_entire_line);
    }

    let unclosed = "<svg width=\"40\" height=\"20\">\n<rect/>";
    let buf_u = TextBuffer::new(unclosed);
    let syn_u = DocumentSyntax::parse(&buf_u);
    let ctx_u = ProjectionContext {
        selection: &(0..0),
        focused_ever: false,
        ..ctx
    };
    assert!(!project_line(&buf_u, &syn_u, 0, &ctx_u).hide_entire_line);
    assert!(!project_line(&buf_u, &syn_u, 1, &ctx_u).hide_entire_line);
}
