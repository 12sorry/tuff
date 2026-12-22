//! Tests for the GPUI palette wrapper around `tuff_live_core::highlight`.

use tuff_live::{BasicCodeHighlighter, CodeHighlighter, LiveTheme};

#[test]
fn basic_code_highlighter_is_utf8_safe_and_sorted() {
    let hl = BasicCodeHighlighter::from_theme(&LiveTheme::tuff_dark());
    let line = r#"let msg = "Привет 🌍"; // коммент 42"#;
    let spans = hl.highlight_line("rust", line);
    assert!(!spans.is_empty());

    let mut prev_end = 0usize;
    for sp in &spans {
        assert!(sp.range.start >= prev_end);
        assert!(sp.range.end <= line.len());
        assert!(line.is_char_boundary(sp.range.start));
        assert!(line.is_char_boundary(sp.range.end));
        prev_end = sp.range.end;
    }
    assert_eq!(&line[spans[0].range.clone()], "let");
    assert_eq!(spans[0].color, hl.keyword);
    assert!(spans.iter().any(|s| s.color == hl.string));
    assert!(spans.iter().any(|s| s.color == hl.comment));
}
