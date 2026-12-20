//! UTF-8 text buffer with cached line starts and UTF-16 offset conversion.

use std::ops::Range;

/// Canonical UTF-8 document buffer with O(log N) line lookup.
#[derive(Clone, Debug)]
pub struct TextBuffer {
    text: String,
    line_starts: Vec<usize>,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextBuffer {
    /// Create a new buffer from `text`.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let line_starts = compute_line_starts(&text);
        Self { text, line_starts }
    }

    /// Borrow the full UTF-8 document text.
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Total length in UTF-8 bytes.
    #[inline]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether the buffer is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Number of logical lines (always >= 1).
    #[inline]
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte range of line `line_ix` including any trailing `\r\n` or `\n`.
    pub fn line_full_range(&self, line_ix: usize) -> Range<usize> {
        let line_ix = line_ix.min(self.line_starts.len().saturating_sub(1));
        let start = self.line_starts[line_ix];
        let end = self
            .line_starts
            .get(line_ix + 1)
            .copied()
            .unwrap_or(self.text.len());
        start..end
    }

    /// Byte range of line `line_ix` excluding trailing `\n` / `\r\n`.
    pub fn line_range(&self, line_ix: usize) -> Range<usize> {
        let full = self.line_full_range(line_ix);
        let slice = &self.text[full.clone()];
        let trimmed = slice
            .strip_suffix("\r\n")
            .or_else(|| slice.strip_suffix('\n'))
            .unwrap_or(slice);
        full.start..(full.start + trimmed.len())
    }

    /// Borrow line `line_ix` without its trailing newline.
    pub fn line_text(&self, line_ix: usize) -> &str {
        let range = self.line_range(line_ix);
        &self.text[range]
    }

    /// Map a UTF-8 byte offset to its logical line index.
    pub fn byte_to_line(&self, byte: usize) -> usize {
        let clamped = self.clamp_char_boundary(byte);
        match self.line_starts.binary_search(&clamped) {
            Ok(ix) => ix,
            Err(ix) => ix.saturating_sub(1),
        }
    }

    /// Replace a UTF-8 byte range with `replacement` and return the inserted range.
    pub fn replace_range(&mut self, range: Range<usize>, replacement: &str) -> Range<usize> {
        let start = self.clamp_char_boundary(range.start);
        let end = self.clamp_char_boundary(range.end.max(start));
        self.text.replace_range(start..end, replacement);
        self.line_starts = compute_line_starts(&self.text);
        start..(start + replacement.len())
    }

    /// Replace the entire document text.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.line_starts = compute_line_starts(&self.text);
    }

    /// Clamp `byte` to a valid UTF-8 char boundary inside `0..=self.len()`.
    pub fn clamp_char_boundary(&self, byte: usize) -> usize {
        let mut b = byte.min(self.text.len());
        while b > 0 && !self.text.is_char_boundary(b) {
            b -= 1;
        }
        b
    }

    /// Clamp a byte range to valid UTF-8 char boundaries with `start <= end`.
    pub fn clamp_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.clamp_char_boundary(range.start);
        let end = self.clamp_char_boundary(range.end);
        if start <= end {
            start..end
        } else {
            end..start
        }
    }

    /// Return the previous UTF-8 char boundary before `byte` (or `0`).
    pub fn prev_char_boundary(&self, byte: usize) -> usize {
        let mut b = self.clamp_char_boundary(byte);
        if b == 0 {
            return 0;
        }
        b -= 1;
        while b > 0 && !self.text.is_char_boundary(b) {
            b -= 1;
        }
        b
    }

    /// Return the next UTF-8 char boundary after `byte` (or `self.len()`).
    pub fn next_char_boundary(&self, byte: usize) -> usize {
        let mut b = self.clamp_char_boundary(byte);
        if b >= self.text.len() {
            return self.text.len();
        }
        b += 1;
        while b < self.text.len() && !self.text.is_char_boundary(b) {
            b += 1;
        }
        b
    }

    /// Return the UTF-8 byte range of the word/run under `byte` on the same line.
    pub fn word_range_at(&self, byte: usize) -> Range<usize> {
        let clamped = self.clamp_char_boundary(byte);
        let line_ix = self.byte_to_line(clamped);
        let line_range = self.line_range(line_ix);
        if line_range.is_empty() {
            return clamped..clamped;
        }
        let line_text = &self.text[line_range.clone()];
        let rel = clamped.saturating_sub(line_range.start);

        let anchor = if rel < line_text.len() {
            let ch = line_text[rel..].chars().next();
            ch.map(|c| (rel, c))
        } else {
            line_text[..rel].char_indices().next_back()
        };
        let Some((anchor_rel, anchor_ch)) = anchor else {
            return clamped..clamped;
        };
        let target = char_class(anchor_ch);

        let mut start_rel = anchor_rel;
        for (idx, ch) in line_text[..anchor_rel].char_indices().rev() {
            if char_class(ch) == target {
                start_rel = idx;
            } else {
                break;
            }
        }
        let mut end_rel = anchor_rel + anchor_ch.len_utf8();
        for (idx, ch) in line_text[end_rel..].char_indices() {
            if char_class(ch) == target {
                end_rel = anchor_rel + anchor_ch.len_utf8() + idx + ch.len_utf8();
            } else {
                break;
            }
        }
        (line_range.start + start_rel)..(line_range.start + end_rel)
    }

    /// Move backward to the start of the previous word.
    pub fn prev_word_boundary(&self, byte: usize) -> usize {
        let mut pos = self.clamp_char_boundary(byte);
        if pos == 0 {
            return 0;
        }
        let mut chars = self.text[..pos].char_indices().rev();
        let mut skip_ws = true;
        let mut target_class = None;
        for (idx, ch) in &mut chars {
            let cls = char_class(ch);
            if skip_ws {
                if cls == CharClass::Whitespace {
                    pos = idx;
                    continue;
                }
                skip_ws = false;
                target_class = Some(cls);
                pos = idx;
            } else if Some(cls) == target_class {
                pos = idx;
            } else {
                break;
            }
        }
        pos
    }

    /// Move forward to the end of the next word.
    pub fn next_word_boundary(&self, byte: usize) -> usize {
        let pos = self.clamp_char_boundary(byte);
        if pos >= self.text.len() {
            return self.text.len();
        }
        let mut skip_ws = true;
        let mut target_class = None;
        let mut out = self.text.len();
        for (rel, ch) in self.text[pos..].char_indices() {
            let cls = char_class(ch);
            if skip_ws {
                if cls == CharClass::Whitespace {
                    continue;
                }
                skip_ws = false;
                target_class = Some(cls);
                out = pos + rel + ch.len_utf8();
            } else if Some(cls) == target_class {
                out = pos + rel + ch.len_utf8();
            } else {
                break;
            }
        }
        out
    }

    /// Convert a UTF-8 byte offset to a UTF-16 code-unit offset.
    pub fn offset_to_utf16(&self, byte: usize) -> usize {
        let b = self.clamp_char_boundary(byte);
        self.text[..b].encode_utf16().count()
    }

    /// Convert a UTF-16 code-unit offset to a UTF-8 byte offset.
    pub fn utf16_to_offset(&self, utf16: usize) -> usize {
        let mut seen = 0usize;
        for (idx, ch) in self.text.char_indices() {
            if seen >= utf16 {
                return idx;
            }
            seen += ch.len_utf16();
        }
        self.text.len()
    }

    /// Convert a UTF-8 byte range to UTF-16 code units.
    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    /// Convert a UTF-16 code-unit range to UTF-8 bytes.
    pub fn utf16_to_range(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_offset(range.start)..self.utf16_to_offset(range.end)
    }

    /// Slice text safely across a clamped byte range.
    pub fn slice(&self, range: Range<usize>) -> &str {
        let clamped = self.clamp_range(range);
        &self.text[clamped]
    }
}

fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::with_capacity(64);
    starts.push(0);
    for (idx, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}
