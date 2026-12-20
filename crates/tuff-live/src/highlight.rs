//! Pluggable syntax highlighting for fenced code blocks in `tuff-live`.

use std::ops::Range;

use gpui_kit::{rgb, Hsla};

use crate::theme::LiveTheme;

/// A single highlighted UTF-8 byte range inside a projected code line.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeHighlightSpan {
    pub range: Range<usize>,
    pub color: Hsla,
    pub bold: bool,
    pub italic: bool,
}

/// Host-pluggable line highlighter for fenced code blocks (e.g. `syntect` or `tree-sitter`).
pub trait CodeHighlighter: Send + Sync {
    /// Highlight a single line of code written in `lang` (first info-string token).
    ///
    /// Returned ranges should be sorted, non-overlapping, and on UTF-8 char boundaries
    /// within `0..line.len()`.
    fn highlight_line(&self, lang: &str, line: &str) -> Vec<CodeHighlightSpan>;
}

/// Lightweight, zero-dependency tokenizer for common languages in fenced code blocks.
#[derive(Clone, Debug)]
pub struct BasicCodeHighlighter {
    pub keyword: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub number: Hsla,
    pub type_name: Hsla,
    pub macro_or_attr: Hsla,
}

impl BasicCodeHighlighter {
    /// Build a highlighter palette adapted to the lightness of `theme.background`.
    pub fn from_theme(theme: &LiveTheme) -> Self {
        if theme.background.l < 0.5 {
            // Dark theme palette
            Self {
                keyword: rgb(0xe0875a).into(),
                string: rgb(0xa6c48a).into(),
                comment: rgb(0x7c8279).into(),
                number: rgb(0xd7a86e).into(),
                type_name: rgb(0x88b4c4).into(),
                macro_or_attr: rgb(0xc49bbb).into(),
            }
        } else {
            // Light theme palette
            Self {
                keyword: rgb(0x9e3f16).into(),
                string: rgb(0x3a6b2e).into(),
                comment: rgb(0x6e736a).into(),
                number: rgb(0x8a5a14).into(),
                type_name: rgb(0x285e75).into(),
                macro_or_attr: rgb(0x733b6a).into(),
            }
        }
    }
}

impl CodeHighlighter for BasicCodeHighlighter {
    fn highlight_line(&self, lang: &str, line: &str) -> Vec<CodeHighlightSpan> {
        let token = lang
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let lang_kind = LangKind::from_tag(&token);
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut out = Vec::new();
        let mut i = 0usize;

        // Rust attributes (`#[...]` / `#![...]`) on their own line.
        if lang_kind == LangKind::Rust {
            let trimmed_start = bytes.iter().take_while(|b| b.is_ascii_whitespace()).count();
            if bytes[trimmed_start..].starts_with(b"#[")
                || bytes[trimmed_start..].starts_with(b"#![")
            {
                out.push(CodeHighlightSpan {
                    range: trimmed_start..len,
                    color: self.macro_or_attr,
                    bold: false,
                    italic: false,
                });
                return out;
            }
        }

        while i < len {
            // Line comments.
            if lang_kind.has_slash_comment() && bytes[i..].starts_with(b"//")
                || lang_kind.has_hash_comment() && bytes[i] == b'#'
                || lang_kind.has_dash_comment() && bytes[i..].starts_with(b"--")
            {
                out.push(CodeHighlightSpan {
                    range: i..len,
                    color: self.comment,
                    bold: false,
                    italic: true,
                });
                break;
            }

            // String literals (`"`, `'`, and `` ` `` for JS/TS/Go).
            let quote = bytes[i];
            if quote == b'"'
                || (quote == b'\'' && lang_kind != LangKind::Rust)
                || (quote == b'`' && matches!(lang_kind, LangKind::JsTs | LangKind::Go))
            {
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        let step = next_char_len(line, i + 1);
                        i = (i + 1 + step).min(len);
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += next_char_len(line, i);
                }
                out.push(CodeHighlightSpan {
                    range: start..i,
                    color: self.string,
                    bold: false,
                    italic: false,
                });
                continue;
            }

            // Rust char literal (`'a'`, `'\n'`).
            if quote == b'\'' && lang_kind == LangKind::Rust {
                if let Some(end) = rust_char_literal_end(line, i) {
                    out.push(CodeHighlightSpan {
                        range: i..end,
                        color: self.string,
                        bold: false,
                        italic: false,
                    });
                    i = end;
                    continue;
                }
                i += 1;
                continue;
            }

            // Numeric literals.
            if bytes[i].is_ascii_digit() && (i == 0 || !is_ident_continue(bytes[i - 1])) {
                let start = i;
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric()
                        || bytes[i] == b'_'
                        || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)))
                {
                    i += 1;
                }
                out.push(CodeHighlightSpan {
                    range: start..i,
                    color: self.number,
                    bold: false,
                    italic: false,
                });
                continue;
            }

            // Identifiers, keywords, types, and Rust macros.
            if is_ident_start(bytes[i]) {
                let start = i;
                i += 1;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                let word = &line[start..i];
                if lang_kind == LangKind::Rust
                    && bytes.get(i) == Some(&b'!')
                    && bytes.get(i + 1) != Some(&b'=')
                {
                    out.push(CodeHighlightSpan {
                        range: start..(i + 1),
                        color: self.macro_or_attr,
                        bold: false,
                        italic: false,
                    });
                    i += 1;
                    continue;
                }
                if is_keyword(lang_kind, word) {
                    out.push(CodeHighlightSpan {
                        range: start..i,
                        color: self.keyword,
                        bold: true,
                        italic: false,
                    });
                } else if is_type_name(word) {
                    out.push(CodeHighlightSpan {
                        range: start..i,
                        color: self.type_name,
                        bold: false,
                        italic: false,
                    });
                }
                continue;
            }

            i += next_char_len(line, i);
        }

        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LangKind {
    Rust,
    Python,
    JsTs,
    Go,
    C,
    Shell,
    Sql,
    Data,
    Generic,
}

impl LangKind {
    fn from_tag(tag: &str) -> Self {
        match tag {
            "rust" | "rs" => Self::Rust,
            "python" | "py" => Self::Python,
            "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" | "mjs" | "cjs" => Self::JsTs,
            "go" | "golang" => Self::Go,
            "c" | "cpp" | "c++" | "cc" | "h" | "hpp" | "java" | "zig" | "swift" | "kotlin" => {
                Self::C
            }
            "sh" | "bash" | "zsh" | "shell" | "fish" => Self::Shell,
            "sql" => Self::Sql,
            "json" | "toml" | "yaml" | "yml" | "ini" => Self::Data,
            _ => Self::Generic,
        }
    }

    fn has_slash_comment(self) -> bool {
        matches!(
            self,
            Self::Rust | Self::JsTs | Self::Go | Self::C | Self::Data
        )
    }

    fn has_hash_comment(self) -> bool {
        matches!(self, Self::Python | Self::Shell | Self::Data)
    }

    fn has_dash_comment(self) -> bool {
        self == Self::Sql
    }
}

fn next_char_len(s: &str, byte_ix: usize) -> usize {
    s.get(byte_ix..)
        .and_then(|rest| rest.chars().next())
        .map_or(1, char::len_utf8)
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_type_name(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && word.len() >= 2 && chars.any(|c| c.is_ascii_lowercase())
}

fn rust_char_literal_end(line: &str, start: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'\\' {
        i += 1;
        if i >= bytes.len() {
            return None;
        }
        i += next_char_len(line, i);
    } else {
        i += next_char_len(line, i);
    }
    (bytes.get(i) == Some(&b'\'')).then_some(i + 1)
}

fn is_keyword(lang: LangKind, word: &str) -> bool {
    match lang {
        LangKind::Rust => matches!(
            word,
            "fn" | "let"
                | "mut"
                | "const"
                | "static"
                | "pub"
                | "struct"
                | "enum"
                | "trait"
                | "impl"
                | "for"
                | "in"
                | "while"
                | "loop"
                | "if"
                | "else"
                | "match"
                | "return"
                | "break"
                | "continue"
                | "use"
                | "mod"
                | "crate"
                | "self"
                | "Self"
                | "super"
                | "where"
                | "as"
                | "type"
                | "async"
                | "await"
                | "move"
                | "ref"
                | "true"
                | "false"
        ),
        LangKind::Python => matches!(
            word,
            "def"
                | "class"
                | "return"
                | "if"
                | "elif"
                | "else"
                | "for"
                | "in"
                | "while"
                | "break"
                | "continue"
                | "import"
                | "from"
                | "as"
                | "with"
                | "try"
                | "except"
                | "finally"
                | "raise"
                | "lambda"
                | "pass"
                | "yield"
                | "async"
                | "await"
                | "and"
                | "or"
                | "not"
                | "is"
                | "None"
                | "True"
                | "False"
        ),
        LangKind::JsTs => matches!(
            word,
            "function"
                | "const"
                | "let"
                | "var"
                | "return"
                | "if"
                | "else"
                | "for"
                | "of"
                | "in"
                | "while"
                | "break"
                | "continue"
                | "switch"
                | "case"
                | "default"
                | "try"
                | "catch"
                | "finally"
                | "throw"
                | "class"
                | "extends"
                | "new"
                | "import"
                | "export"
                | "from"
                | "async"
                | "await"
                | "interface"
                | "type"
                | "true"
                | "false"
                | "null"
                | "undefined"
        ),
        LangKind::Go => matches!(
            word,
            "func"
                | "package"
                | "import"
                | "var"
                | "const"
                | "type"
                | "struct"
                | "interface"
                | "map"
                | "chan"
                | "return"
                | "if"
                | "else"
                | "for"
                | "range"
                | "switch"
                | "case"
                | "default"
                | "defer"
                | "go"
                | "select"
                | "break"
                | "continue"
                | "true"
                | "false"
                | "nil"
        ),
        LangKind::C => matches!(
            word,
            "int"
                | "char"
                | "void"
                | "float"
                | "double"
                | "bool"
                | "struct"
                | "enum"
                | "typedef"
                | "const"
                | "static"
                | "extern"
                | "return"
                | "if"
                | "else"
                | "for"
                | "while"
                | "do"
                | "switch"
                | "case"
                | "default"
                | "break"
                | "continue"
                | "class"
                | "public"
                | "private"
                | "template"
                | "auto"
                | "true"
                | "false"
                | "nullptr"
        ),
        LangKind::Shell => matches!(
            word,
            "if" | "then"
                | "else"
                | "elif"
                | "fi"
                | "for"
                | "in"
                | "do"
                | "done"
                | "while"
                | "case"
                | "esac"
                | "function"
                | "return"
                | "export"
                | "local"
                | "echo"
                | "exit"
                | "true"
                | "false"
        ),
        LangKind::Sql => {
            let up = word.to_ascii_uppercase();
            matches!(
                up.as_str(),
                "SELECT"
                    | "FROM"
                    | "WHERE"
                    | "INSERT"
                    | "INTO"
                    | "VALUES"
                    | "UPDATE"
                    | "SET"
                    | "DELETE"
                    | "CREATE"
                    | "TABLE"
                    | "DROP"
                    | "ALTER"
                    | "JOIN"
                    | "LEFT"
                    | "RIGHT"
                    | "INNER"
                    | "ON"
                    | "AND"
                    | "OR"
                    | "NOT"
                    | "ORDER"
                    | "BY"
                    | "GROUP"
                    | "LIMIT"
                    | "AS"
                    | "NULL"
                    | "TRUE"
                    | "FALSE"
            )
        }
        LangKind::Data => matches!(word, "true" | "false" | "null"),
        LangKind::Generic => false,
    }
}
