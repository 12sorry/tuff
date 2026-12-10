//! Pure helpers for the vim-style motions.
//!
//! Offsets are UTF-8 byte offsets into the document string. Keeping the
//! arithmetic here makes the key handler in `app.rs` readable and lets the
//! motions be tested without a window.

/// Map a Cyrillic key (Russian layout) to the Latin key on the same physical
/// key, so Vim commands work without switching the layout.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    pub linewise: bool,
    pub blockwise: bool,
}

/// Vim registers: unnamed, yank, small delete, numbered and a-z / A-Z.
#[derive(Clone, Debug, Default)]
pub struct Registers {
    values: std::collections::HashMap<char, Register>,
}

impl Registers {
    pub fn read(&self, target: Option<char>) -> Option<Register> {
        let target = target.unwrap_or('"');
        if target == '_' {
            return None;
        }
        let name = if target.is_ascii_uppercase() {
            target.to_ascii_lowercase()
        } else {
            target
        };
        self.values.get(&name).cloned()
    }

    /// Store deleted/yanked text. Returns the unnamed value (unless the
    /// black-hole register was selected).
    pub fn write(
        &mut self,
        target: Option<char>,
        text: String,
        linewise: bool,
        delete: bool,
    ) -> Option<Register> {
        let target = target.unwrap_or('"');
        if target == '_' || text.is_empty() {
            return None;
        }
        let value = Register {
            text,
            linewise,
            blockwise: false,
        };
        self.values.insert('"', value.clone());
        if delete {
            if linewise || value.text.contains('\n') {
                for number in (1..9).rev() {
                    let from = char::from(b'0' + number);
                    if let Some(previous) = self.values.get(&from).cloned() {
                        self.values.insert(char::from(b'0' + number + 1), previous);
                    }
                }
                self.values.insert('1', value.clone());
            } else {
                self.values.insert('-', value.clone());
            }
        } else if target == '"' {
            self.values.insert('0', value.clone());
        }
        if target.is_ascii_alphabetic() {
            let name = if target.is_ascii_uppercase() {
                target.to_ascii_lowercase()
            } else {
                target
            };
            if target.is_ascii_uppercase() {
                if let Some(existing) = self.values.get_mut(&name) {
                    existing.text.push_str(&value.text);
                    existing.linewise = linewise;
                } else {
                    self.values.insert(name, value.clone());
                }
            } else {
                self.values.insert(name, value.clone());
            }
        }
        Some(value)
    }

    /// Store a blockwise (visual block) yank. Blockwise values keep their
    /// rectangle shape so that `p` can paste them column-by-column.
    pub fn write_block(&mut self, target: Option<char>, text: String) -> Option<Register> {
        let target = target.unwrap_or('"');
        if target == '_' || text.is_empty() {
            return None;
        }
        let value = Register {
            text,
            linewise: false,
            blockwise: true,
        };
        self.values.insert('"', value.clone());
        self.values.insert('0', value.clone());
        if target.is_ascii_alphabetic() {
            let name = target.to_ascii_lowercase();
            if target.is_ascii_uppercase() {
                if let Some(existing) = self.values.get_mut(&name) {
                    existing.text.push('\n');
                    existing.text.push_str(&value.text);
                } else {
                    self.values.insert(name, value.clone());
                }
            } else {
                self.values.insert(name, value.clone());
            }
        }
        Some(value)
    }
}

pub(crate) fn langmap(key: &str) -> String {
    if key.chars().count() != 1 {
        return key.to_owned();
    }
    let ch = key.chars().next().unwrap_or('\0');
    let lower = ch.to_lowercase().next().unwrap_or(ch);
    let mapped = match lower {
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'х' => '[',
        'ъ' => ']',
        'ф' => 'a',
        'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'э' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ё' => '`',
        _ => return key.to_owned(),
    };
    if ch.is_uppercase() {
        shift_key(&mapped.to_string())
    } else {
        mapped.to_string()
    }
}

pub(crate) fn shift_key(key: &str) -> String {
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return key.to_owned();
    };
    if ch.is_ascii_lowercase() {
        return ch.to_ascii_uppercase().to_string();
    }
    let shifted = match ch {
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        _ => ch,
    };
    shifted.to_string()
}

pub(crate) fn find_char(
    text: &str,
    offset: usize,
    needle: char,
    forward: bool,
    count: usize,
) -> Option<usize> {
    let (start, end) = line_bounds(text, offset);
    let count = count.max(1);
    if forward {
        let mut found = 0;
        let mut position = offset
            + text[offset..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0);
        while position < end {
            let ch = text[position..].chars().next()?;
            position += ch.len_utf8();
            if ch == needle {
                found += 1;
                if found == count {
                    return Some(position - ch.len_utf8());
                }
            }
        }
    } else {
        let mut found = 0;
        let mut position = offset;
        while position > start {
            let ch = text[..position].chars().next_back()?;
            position -= ch.len_utf8();
            if ch == needle {
                found += 1;
                if found == count {
                    return Some(position);
                }
            }
        }
    }
    None
}

pub(crate) fn line_offset(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut offset = 0;
    for _ in 0..line {
        match text[offset..].find('\n') {
            Some(index) => offset += index + 1,
            None => return text.len(),
        }
    }
    offset
}

pub(crate) fn row_col(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let start = text[..offset]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let row = text[..start].bytes().filter(|byte| *byte == b'\n').count();
    let col = text[start..offset].chars().count();
    (row, col)
}

pub(crate) fn row_count(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count() + 1
}

pub(crate) fn line_chars(text: &str, row: usize) -> usize {
    let start = line_offset(text, row);
    if start >= text.len() {
        return 0;
    }
    let end = text[start..]
        .find('\n')
        .map(|index| start + index)
        .unwrap_or(text.len());
    text[start..end].chars().count()
}

pub(crate) fn offset_at_row_col(text: &str, row: usize, col: usize) -> usize {
    let start = line_offset(text, row);
    if start >= text.len() {
        return text.len();
    }
    let end = text[start..]
        .find('\n')
        .map(|index| start + index)
        .unwrap_or(text.len());
    let mut position = start;
    for _ in 0..col {
        if position >= end {
            break;
        }
        position += text[position..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    position
}

pub(crate) fn line_bounds(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let start = text[..offset]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let end = text[offset..]
        .find('\n')
        .map(|index| offset + index)
        .unwrap_or(text.len());
    (start, end)
}

/// Keep a Normal/Visual-mode cursor off the newline of a non-empty line.
pub(crate) fn clamp_normal(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    let (start, end) = line_bounds(text, offset);
    if offset == end && end < text.len() && start < end {
        char_prev(text, offset)
    } else {
        offset
    }
}

pub(crate) fn char_prev(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

pub(crate) fn char_next(text: &str, offset: usize) -> usize {
    text[offset.min(text.len())..]
        .chars()
        .next()
        .map(|ch| offset + ch.len_utf8())
        .unwrap_or(text.len())
}

pub(crate) fn offset_at_column(text: &str, start: usize, end: usize, column: usize) -> usize {
    text[start..end]
        .char_indices()
        .nth(column)
        .map(|(index, _)| start + index)
        .unwrap_or(end)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

pub(crate) fn word_char_at(text: &str, offset: usize) -> bool {
    text.get(offset.min(text.len())..)
        .and_then(|rest| rest.chars().next())
        .map(is_word_char)
        .unwrap_or(false)
}

pub(crate) fn non_blank_at(text: &str, offset: usize) -> bool {
    text.get(offset.min(text.len())..)
        .and_then(|rest| rest.chars().next())
        .map(|ch| !ch.is_whitespace())
        .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Blank,
    Word,
    Punct,
}

fn word_class(ch: char, big: bool) -> WordClass {
    if ch.is_whitespace() {
        WordClass::Blank
    } else if big || is_word_char(ch) {
        WordClass::Word
    } else {
        WordClass::Punct
    }
}

fn class_at(text: &str, offset: usize, big: bool) -> Option<WordClass> {
    text.get(offset..)
        .and_then(|rest| rest.chars().next())
        .map(|ch| word_class(ch, big))
}

/// `w`: skip the current word (or punctuation run), then the blanks after it.
pub(crate) fn word_next(text: &str, offset: usize) -> usize {
    word_next_kind(text, offset, false)
}

pub(crate) fn big_word_next(text: &str, offset: usize) -> usize {
    word_next_kind(text, offset, true)
}

fn word_next_kind(text: &str, offset: usize, big: bool) -> usize {
    let mut position = offset.min(text.len());
    let Some(start_class) = class_at(text, position, big) else {
        return text.len();
    };
    if start_class != WordClass::Blank {
        while position < text.len() && class_at(text, position, big) == Some(start_class) {
            position = char_next(text, position);
        }
    }
    while position < text.len() && class_at(text, position, big) == Some(WordClass::Blank) {
        position = char_next(text, position);
    }
    position
}

/// `b`: go to the start of the previous word (punctuation counts as a word).
pub(crate) fn word_prev(text: &str, offset: usize) -> usize {
    word_prev_kind(text, offset, false)
}

pub(crate) fn big_word_prev(text: &str, offset: usize) -> usize {
    word_prev_kind(text, offset, true)
}

fn word_prev_kind(text: &str, offset: usize, big: bool) -> usize {
    let mut position = offset.min(text.len());
    if position == 0 {
        return 0;
    }
    position = char_prev(text, position);
    while position > 0 && class_at(text, position, big) == Some(WordClass::Blank) {
        position = char_prev(text, position);
    }
    let Some(class) = class_at(text, position, big) else {
        return 0;
    };
    if class == WordClass::Blank {
        return 0;
    }
    while position > 0 {
        let previous = char_prev(text, position);
        if class_at(text, previous, big) == Some(class) {
            position = previous;
        } else {
            break;
        }
    }
    position
}

/// `e`: step one character forward, skip blanks, then reach the end of the
/// run of the same class.
pub(crate) fn word_end(text: &str, offset: usize) -> usize {
    word_end_kind(text, offset, false)
}

pub(crate) fn big_word_end(text: &str, offset: usize) -> usize {
    word_end_kind(text, offset, true)
}

fn word_end_kind(text: &str, offset: usize, big: bool) -> usize {
    let mut position = offset.min(text.len());
    if position >= text.len() {
        return text.len();
    }
    position = char_next(text, position);
    while position < text.len() && class_at(text, position, big) == Some(WordClass::Blank) {
        position = char_next(text, position);
    }
    let Some(class) = class_at(text, position, big) else {
        return text.len();
    };
    while position < text.len() {
        let next = char_next(text, position);
        if next >= text.len() || class_at(text, next, big) != Some(class) {
            break;
        }
        position = next;
    }
    position
}

/// `ge`: go to the end of the previous word, or to the start of the current
/// word when there is no previous one.
pub(crate) fn word_end_prev(text: &str, offset: usize) -> usize {
    word_end_prev_kind(text, offset, false)
}

pub(crate) fn big_word_end_prev(text: &str, offset: usize) -> usize {
    word_end_prev_kind(text, offset, true)
}

fn word_end_prev_kind(text: &str, offset: usize, big: bool) -> usize {
    let offset = offset.min(text.len());
    if offset == 0 {
        return 0;
    }
    let previous = char_prev(text, offset);
    let at_blank = class_at(text, offset, big) == Some(WordClass::Blank);
    let previous_blank = class_at(text, previous, big) == Some(WordClass::Blank);
    if !at_blank && !previous_blank {
        // Inside a run: walk to its start, then to the end of the run before it.
        let class = class_at(text, offset, big).unwrap_or(WordClass::Word);
        let mut start = offset;
        while start > 0 {
            let before = char_prev(text, start);
            if class_at(text, before, big) == Some(class) {
                start = before;
            } else {
                break;
            }
        }
        if start == 0 {
            return 0;
        }
        let mut position = char_prev(text, start);
        while position > 0 && class_at(text, position, big) == Some(WordClass::Blank) {
            position = char_prev(text, position);
        }
        if class_at(text, position, big) == Some(WordClass::Blank) {
            return start;
        }
        return position;
    }
    let mut position = previous;
    while position > 0 && class_at(text, position, big) == Some(WordClass::Blank) {
        position = char_prev(text, position);
    }
    position
}

pub(crate) fn first_non_blank(text: &str, offset: usize) -> usize {
    let (start, end) = line_bounds(text, offset);
    let mut position = start;
    while position < end {
        let ch = text[position..].chars().next().unwrap_or(' ');
        if ch == ' ' || ch == '\t' {
            position += ch.len_utf8();
        } else {
            break;
        }
    }
    position
}

pub(crate) fn paragraph_next(text: &str, offset: usize) -> usize {
    let mut position = offset.min(text.len());
    while position < text.len() {
        let (_, end) = line_bounds(text, position);
        if end >= text.len() {
            return text.len();
        }
        let next = end + 1;
        let (next_start, next_end) = line_bounds(text, next);
        if text[next_start..next_end].trim().is_empty() {
            return next_start;
        }
        position = next;
    }
    text.len()
}

pub(crate) fn paragraph_prev(text: &str, offset: usize) -> usize {
    let mut position = offset.min(text.len());
    while position > 0 {
        let (start, _) = line_bounds(text, position);
        if start == 0 {
            return 0;
        }
        let previous_end = start - 1;
        let (previous_start, previous_stop) = line_bounds(text, previous_end);
        if text[previous_start..previous_stop].trim().is_empty() {
            return previous_start;
        }
        position = previous_start;
    }
    0
}

pub(crate) fn matching_bracket(text: &str, offset: usize) -> Option<usize> {
    let offset = offset.min(text.len());
    let (_, line_end) = line_bounds(text, offset);
    let mut position = None;
    for (index, ch) in text[offset..line_end].char_indices() {
        if matching_close(ch).is_some() || matching_open(ch).is_some() {
            position = Some(offset + index);
            break;
        }
    }
    let position = position?;
    let ch = text[position..].chars().next()?;
    if let Some(close) = matching_close(ch) {
        let mut depth = 0usize;
        for (index, candidate) in text[position..].char_indices() {
            if candidate == ch {
                depth += 1;
            } else if candidate == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(position + index);
                }
            }
        }
    } else if let Some(open) = matching_open(ch) {
        let mut depth = 0usize;
        for (index, candidate) in text[..=position].char_indices().rev() {
            if candidate == ch {
                depth += 1;
            } else if candidate == open {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
        }
    }
    None
}

fn matching_close(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

fn matching_open(ch: char) -> Option<char> {
    match ch {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

pub(crate) fn paragraph_object(text: &str, offset: usize, around: bool) -> Option<(usize, usize)> {
    let offset = offset.min(text.len());
    let mut start = offset;
    while start > 0 {
        let (line_start, line_end) = line_bounds(text, start);
        if text[line_start..line_end].trim().is_empty() {
            break;
        }
        start = line_start;
        if line_start == 0 {
            break;
        }
        start -= 1;
        let (prev_start, prev_end) = line_bounds(text, start);
        if text[prev_start..prev_end].trim().is_empty() {
            start = line_start;
            break;
        }
    }
    let mut end = offset;
    while end < text.len() {
        let (line_start, line_end) = line_bounds(text, end);
        if text[line_start..line_end].trim().is_empty() {
            break;
        }
        end = if line_end < text.len() {
            line_end + 1
        } else {
            line_end
        };
        if end >= text.len() {
            break;
        }
        let (next_start, next_end) = line_bounds(text, end);
        if text[next_start..next_end].trim().is_empty() {
            if !around {
                end = line_end;
            } else {
                end = (next_end + 1).min(text.len());
            }
            break;
        }
    }
    if start == end {
        None
    } else {
        Some((start, end))
    }
}

pub(crate) fn word_object_class(
    text: &str,
    offset: usize,
    around: bool,
    big: bool,
    count: usize,
) -> Option<(usize, usize)> {
    let len = text.len();
    let offset = offset.min(len);
    if offset >= len {
        return None;
    }
    let class = class_at(text, offset, big)?;
    let count = count.max(1);
    if class == WordClass::Blank {
        let mut start = offset;
        while start > 0 && class_at(text, char_prev(text, start), big) == Some(WordClass::Blank) {
            start = char_prev(text, start);
        }
        let mut end = offset;
        while end < len && class_at(text, end, big) == Some(WordClass::Blank) {
            end = char_next(text, end);
        }
        if !around {
            return Some((start, end));
        }
        // `aw` on blanks also takes the following word (or the previous one
        // when the blanks are the last thing on the line).
        if end < len {
            let next_class = class_at(text, end, big)?;
            let mut next_end = end;
            while next_end < len && class_at(text, next_end, big) == Some(next_class) {
                next_end = char_next(text, next_end);
            }
            return Some((start, next_end));
        }
        let mut word_start = start;
        if word_start > 0 {
            word_start = word_prev_kind(text, word_start, big);
        }
        return Some((word_start.min(start), end));
    }
    // A run of the same class.
    let mut start = offset;
    while start > 0 && class_at(text, char_prev(text, start), big) == Some(class) {
        start = char_prev(text, start);
    }
    let mut end = offset;
    while end < len && class_at(text, end, big) == Some(class) {
        end = char_next(text, end);
    }
    if !around && count > 1 {
        // Vim's `2iw` ends at the start of the second word (the first word
        // plus the blanks after it), `3iw` at the start of the third, etc.
        let mut next = end;
        for step in 1..count {
            while next < len && class_at(text, next, big) == Some(WordClass::Blank) {
                next = char_next(text, next);
            }
            if next >= len {
                break;
            }
            if step + 1 < count {
                let next_class = class_at(text, next, big)?;
                while next < len && class_at(text, next, big) == Some(next_class) {
                    next = char_next(text, next);
                }
            }
        }
        end = next;
    }
    if around {
        let mut after = end;
        while after < len && class_at(text, after, big) == Some(WordClass::Blank) {
            after = char_next(text, after);
        }
        if after > end {
            end = after;
        } else {
            let mut before = start;
            while before > 0
                && class_at(text, char_prev(text, before), big) == Some(WordClass::Blank)
            {
                before = char_prev(text, before);
            }
            start = before;
        }
    }
    Some((start, end))
}

pub(crate) fn quote_object(
    text: &str,
    offset: usize,
    quote: char,
    around: bool,
) -> Option<(usize, usize)> {
    let (line_start, line_end) = line_bounds(text, offset);
    let line = &text[line_start..line_end];
    let indices: Vec<usize> = line
        .char_indices()
        .filter(|(_, ch)| *ch == quote)
        .map(|(index, _)| line_start + index)
        .collect();
    if indices.len() < 2 {
        return None;
    }
    let cursor = offset.min(text.len());
    let mut pair = None;
    let mut index = 0;
    while index + 1 < indices.len() {
        let open = indices[index];
        let close = indices[index + 1];
        if cursor >= open && cursor <= close {
            pair = Some((open, close));
            break;
        }
        if cursor < open {
            // Vim takes the next pair when the cursor is before it.
            pair = Some((open, close));
            break;
        }
        index += 2;
    }
    let (open, close) = pair?;
    if around {
        Some((open, (close + quote.len_utf8()).min(text.len())))
    } else {
        Some((open + quote.len_utf8(), close))
    }
}

pub(crate) fn bracket_object(
    text: &str,
    offset: usize,
    open: char,
    close: char,
    around: bool,
) -> Option<(usize, usize)> {
    let mut stack: Vec<usize> = Vec::new();
    let mut best: Option<(usize, usize)> = None;
    for (index, ch) in text.char_indices() {
        if ch == open {
            stack.push(index);
        } else if ch == close {
            if let Some(start) = stack.pop() {
                if offset >= start && offset <= index {
                    let candidate = (start, index);
                    if best.is_none_or(|(best_start, best_end)| {
                        candidate.0 >= best_start && candidate.1 <= best_end
                    }) {
                        best = Some(candidate);
                    }
                }
            }
        }
    }
    let (start, end) = best?;
    if around {
        Some((start, (end + close.len_utf8()).min(text.len())))
    } else {
        Some(((start + open.len_utf8()).min(text.len()), end))
    }
}

pub(crate) fn bracket_object_count(
    text: &str,
    offset: usize,
    open: char,
    close: char,
    around: bool,
    count: usize,
) -> Option<(usize, usize)> {
    let mut pair = bracket_object(text, offset, open, close, around)?;
    for _ in 1..count.max(1) {
        let start = pair.0;
        let mut depth = 0usize;
        let mut outer_open = None;
        for (index, ch) in text[..start].char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                if depth == 0 {
                    outer_open = Some(index);
                    break;
                }
                depth -= 1;
            }
        }
        let outer_open = outer_open?;
        let mut depth = 0usize;
        let mut outer_close = None;
        for (index, ch) in text[outer_open..].char_indices() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    outer_close = Some(outer_open + index);
                    break;
                }
            }
        }
        let outer_close = outer_close?;
        pair = if around {
            (outer_open, outer_close + close.len_utf8())
        } else {
            (outer_open + open.len_utf8(), outer_close)
        };
    }
    Some(pair)
}

pub(crate) fn find_match(
    text: &str,
    pattern: &str,
    from: usize,
    forward: bool,
    ignore_case: bool,
) -> Option<usize> {
    if pattern.is_empty() {
        return None;
    }
    if ignore_case {
        let haystack = text.to_lowercase();
        let needle = pattern.to_lowercase();
        if forward {
            haystack
                .get(from..)?
                .find(&needle)
                .map(|index| from + index)
        } else {
            haystack.get(..from.min(haystack.len()))?.rfind(&needle)
        }
    } else if forward {
        text.get(from..)?.find(pattern).map(|index| from + index)
    } else {
        text.get(..from.min(text.len()))?.rfind(pattern)
    }
}

fn sentence_terminator(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?')
}

/// Start of the sentence containing `offset`.
pub(crate) fn sentence_start(text: &str, offset: usize) -> usize {
    let len = text.len();
    let offset = offset.min(len);
    let mut start = 0;
    let mut position = 0;
    while position < len {
        let ch = text[position..].chars().next().unwrap_or(' ');
        if sentence_terminator(ch) {
            let mut after = char_next(text, position);
            while after < len {
                let next = text[after..].chars().next().unwrap_or(' ');
                if matches!(next, '"' | '\'' | ')' | ']' | '}') {
                    after = char_next(text, after);
                } else {
                    break;
                }
            }
            let followed = text[after..].chars().next();
            if followed.map(char::is_whitespace).unwrap_or(true) {
                let mut next_start = after;
                let mut newlines = 0;
                while next_start < len {
                    let next = text[next_start..].chars().next().unwrap_or(' ');
                    if next == '\n' {
                        newlines += 1;
                        if newlines >= 2 {
                            next_start = char_next(text, next_start);
                            break;
                        }
                    }
                    if next.is_whitespace() {
                        next_start = char_next(text, next_start);
                    } else {
                        break;
                    }
                }
                if offset >= next_start {
                    start = next_start;
                } else {
                    break;
                }
            }
        }
        position = char_next(text, position);
    }
    start.min(offset)
}

/// End (exclusive) of the sentence at `start`, including its terminator.
pub(crate) fn sentence_end(text: &str, start: usize) -> usize {
    let len = text.len();
    let mut position = start.min(len);
    while position < len {
        let ch = text[position..].chars().next().unwrap_or(' ');
        if ch == '\n' {
            let (_, line_end) = line_bounds(text, position);
            let next = if line_end < len { line_end + 1 } else { len };
            let (next_start, next_end) = line_bounds(text, next);
            if next >= len || text[next_start..next_end].trim().is_empty() {
                return position;
            }
        }
        if sentence_terminator(ch) {
            let mut after = char_next(text, position);
            while after < len {
                let next = text[after..].chars().next().unwrap_or(' ');
                if matches!(next, '"' | '\'' | ')' | ']' | '}') {
                    after = char_next(text, after);
                } else {
                    break;
                }
            }
            let followed = text[after..].chars().next();
            if followed.map(char::is_whitespace).unwrap_or(true) {
                return after;
            }
        }
        position = char_next(text, position);
    }
    len
}

/// `(`, `)`: start of the next/previous sentence.
pub(crate) fn sentence_next(text: &str, offset: usize) -> usize {
    let len = text.len();
    let mut position = offset.min(len);
    if position < len {
        position = char_next(text, position);
    }
    while position < len {
        let ch = text[position..].chars().next().unwrap_or(' ');
        if sentence_terminator(ch) {
            let mut after = char_next(text, position);
            while after < len {
                let next = text[after..].chars().next().unwrap_or(' ');
                if matches!(next, '"' | '\'' | ')' | ']' | '}') {
                    after = char_next(text, after);
                } else {
                    break;
                }
            }
            let followed = text[after..].chars().next();
            if followed.map(char::is_whitespace).unwrap_or(true) {
                let mut target = after;
                while target < len {
                    let next = text[target..].chars().next().unwrap_or(' ');
                    if next.is_whitespace() {
                        target = char_next(text, target);
                    } else {
                        break;
                    }
                }
                return target;
            }
        }
        position = char_next(text, position);
    }
    len
}

pub(crate) fn sentence_prev(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    if offset == 0 {
        return 0;
    }
    let mut position = char_prev(text, offset);
    while position > 0 {
        let ch = text[position..].chars().next().unwrap_or(' ');
        if sentence_terminator(ch) {
            let mut after = char_next(text, position);
            while after < text.len() {
                let next = text[after..].chars().next().unwrap_or(' ');
                if matches!(next, '"' | '\'' | ')' | ']' | '}') {
                    after = char_next(text, after);
                } else {
                    break;
                }
            }
            let followed = text[after..].chars().next();
            if followed.map(char::is_whitespace).unwrap_or(true) {
                let mut target = after;
                while target < text.len() {
                    let next = text[target..].chars().next().unwrap_or(' ');
                    if next.is_whitespace() {
                        target = char_next(text, target);
                    } else {
                        break;
                    }
                }
                if target < offset {
                    return target;
                }
            }
        }
        position = char_prev(text, position);
    }
    0
}

/// Basic HTML/XML tag object. Finds the innermost `<tag>` around the cursor.
pub(crate) fn tag_object(text: &str, offset: usize, around: bool) -> Option<(usize, usize)> {
    let len = text.len();
    let cursor = offset.min(len);
    let mut search = char_next(text, cursor).min(len);
    loop {
        let open = text[..search].rfind('<')?;
        let after = open + 1;
        if after >= len || text[after..].starts_with('/') || text[after..].starts_with('!') {
            if open == 0 {
                return None;
            }
            search = open;
            continue;
        }
        let name_end = text[after..]
            .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
            .map(|index| after + index)?;
        let name = &text[after..name_end];
        if name.is_empty() {
            if open == 0 {
                return None;
            }
            search = open;
            continue;
        }
        let close_gt = text[after..].find('>')? + after;
        // Self-closing tag.
        if close_gt > after && text[..close_gt].ends_with('/') {
            if open == 0 {
                return None;
            }
            search = open;
            continue;
        }
        let close = format!("</{name}");
        let mut depth = 1usize;
        let mut position = close_gt + 1;
        let mut close_start = None;
        while position < len {
            let Some(found) = text[position..].find('<').map(|index| position + index) else {
                break;
            };
            if text[found..].starts_with(&close) {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close_start = Some(found);
                    break;
                }
            } else if text[found + 1..].starts_with(name)
                && text[found + 1 + name.len()..]
                    .chars()
                    .next()
                    .map(|ch| ch.is_whitespace() || ch == '>')
                    .unwrap_or(false)
            {
                depth += 1;
            }
            position = found + 1;
        }
        let close_start = close_start?;
        let close_gt = text[close_start..].find('>')? + close_start;
        if cursor >= open && cursor <= close_gt {
            return if around {
                Some((open, close_gt + 1))
            } else {
                Some((close_gt_of(text, open)?, close_start))
            };
        }
        if open == 0 {
            return None;
        }
        search = open;
    }
}

fn close_gt_of(text: &str, open: usize) -> Option<usize> {
    text[open..].find('>').map(|index| open + index + 1)
}

/// Reflow plain Markdown paragraphs to `width` columns. Headings, list
/// items, quotes, tables and code fences are left untouched.
pub(crate) fn reflow(text: &str, width: usize) -> String {
    let trailing_newline = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut out: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut indent = String::new();

    fn flush(out: &mut Vec<String>, words: &mut Vec<String>, indent: &str, width: usize) {
        if words.is_empty() {
            return;
        }
        let mut line = indent.to_owned();
        for word in words.drain(..) {
            let extra = if line.trim().is_empty() {
                word.len()
            } else {
                1 + word.len()
            };
            if !line.trim().is_empty() && line.chars().count() + extra > width {
                out.push(line.trim_end().to_owned());
                line = format!("{indent}{word}");
            } else if line.trim().is_empty() {
                line = format!("{indent}{word}");
            } else {
                line.push(' ');
                line.push_str(&word);
            }
        }
        if !line.trim().is_empty() {
            out.push(line.trim_end().to_owned());
        }
    }

    for line in body.split('\n') {
        let trimmed = line.trim_start();
        let special = trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('>')
            || trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("+ ")
            || trimmed.starts_with('|')
            || trimmed.starts_with("```")
            || trimmed
                .chars()
                .next()
                .map(|ch| ch.is_ascii_digit())
                .unwrap_or(false)
                && trimmed.contains(". ");
        if special {
            flush(&mut out, &mut words, &indent, width);
            out.push(line.to_owned());
            continue;
        }
        if words.is_empty() {
            indent = line[..line.len() - trimmed.len()].to_owned();
        }
        words.extend(trimmed.split_whitespace().map(str::to_owned));
    }
    flush(&mut out, &mut words, &indent, width);
    let mut result = out.join("\n");
    if trailing_newline {
        result.push('\n');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_follow_vim_rules() {
        let mut registers = Registers::default();
        registers.write(None, "line\n".into(), true, false);
        assert_eq!(registers.read(None).unwrap().text, "line\n");
        assert_eq!(registers.read(Some('0')).unwrap().text, "line\n");

        registers.write(None, "x".into(), false, true);
        assert_eq!(registers.read(Some('-')).unwrap().text, "x");
        assert_eq!(registers.read(None).unwrap().text, "x");

        registers.write(None, "line\n".into(), true, true);
        assert_eq!(registers.read(Some('1')).unwrap().text, "line\n");
        registers.write(None, "second\n".into(), true, true);
        assert_eq!(registers.read(Some('1')).unwrap().text, "second\n");
        assert_eq!(registers.read(Some('2')).unwrap().text, "line\n");

        registers.write(Some('a'), "one".into(), false, false);
        registers.write(Some('A'), " two".into(), false, false);
        assert_eq!(registers.read(Some('a')).unwrap().text, "one two");

        registers.write(Some('_'), "gone".into(), false, true);
        assert_eq!(registers.read(Some('_')), None);
    }

    #[test]
    fn block_coordinates_round_trip() {
        let text = "abc\ndef\nghij\n";
        assert_eq!(row_col(text, 0), (0, 0));
        assert_eq!(row_col(text, 6), (1, 2));
        assert_eq!(row_col(text, 11), (2, 3));
        assert_eq!(offset_at_row_col(text, 1, 1), 5);
        assert_eq!(offset_at_row_col(text, 2, 9), 12);
        assert_eq!(line_chars(text, 2), 4);
        assert_eq!(row_count(text), 4);
    }

    #[test]
    fn block_register_keeps_rectangle() {
        let mut registers = Registers::default();
        let value = registers.write_block(None, "ab\nde".into()).unwrap();
        assert!(value.blockwise);
        assert!(!value.linewise);
        assert_eq!(registers.read(None).unwrap().text, "ab\nde");
        assert_eq!(registers.read(Some('0')).unwrap().text, "ab\nde");
        registers.write_block(Some('a'), "x\ny".into());
        assert!(registers.read(Some('a')).unwrap().blockwise);
    }

    #[test]
    fn find_char_and_word_ends() {
        let text = "one two three\n";
        assert_eq!(find_char(text, 0, 'o', true, 1), Some(6));
        assert_eq!(find_char(text, 8, 'o', false, 1), Some(6));
        assert_eq!(word_end_prev(text, 8), 6);
    }

    #[test]
    fn langmap_maps_russian_letters() {
        assert_eq!(langmap("р"), "h");
        assert_eq!(langmap("л"), "k");
        assert_eq!(langmap("Р"), "H");
        assert_eq!(langmap("a"), "a");
    }

    #[test]
    fn line_bounds_cover_current_line() {
        let text = "one\ntwo\nthree";
        assert_eq!(line_bounds(text, 0), (0, 3));
        assert_eq!(line_bounds(text, 5), (4, 7));
        assert_eq!(line_bounds(text, 9), (8, 13));
    }

    #[test]
    fn char_steps_respect_utf8() {
        let text = "яблоко";
        assert_eq!(char_next(text, 0), 2);
        assert_eq!(char_prev(text, 4), 2);
    }

    #[test]
    fn word_motion_separates_punctuation() {
        let text = "hello, world";
        assert_eq!(word_next(text, 0), 5);
        assert_eq!(word_next(text, 5), 7);
        assert_eq!(word_prev(text, 7), 5);
        assert_eq!(word_prev(text, 5), 0);
    }

    #[test]
    fn word_motions_match_vim() {
        let text = "foo.bar baz";
        assert_eq!(word_next(text, 0), 3);
        assert_eq!(word_next(text, 3), 4);
        assert_eq!(word_next(text, 4), 8);
        assert_eq!(word_end(text, 0), 2);
        assert_eq!(word_end(text, 2), 3);
        assert_eq!(word_end(text, 3), 6);
        assert_eq!(word_prev(text, 4), 3);
        assert_eq!(word_prev(text, 3), 0);

        let text = "foo bar";
        assert_eq!(word_next(text, 4), 7);
        assert_eq!(word_end(text, 2), 6);
        assert_eq!(word_end_prev(text, 4), 2);
        assert_eq!(word_end_prev(text, 6), 2);
        assert_eq!(word_end_prev(text, 5), 2);
        assert_eq!(word_end_prev(text, 1), 0);
        assert_eq!(big_word_next("foo.bar baz", 0), 8);
        assert_eq!(big_word_end_prev("foo.bar baz", 8), 6);
    }

    #[test]
    fn column_lands_on_same_char_column() {
        let text = "abcdef\nxy\nabcdef";
        assert_eq!(offset_at_column(text, 7, 9, 2), 9);
        assert_eq!(offset_at_column(text, 10, 16, 2), 12);
    }
}
