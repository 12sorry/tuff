# tuff-live-core

UI-agnostic, **zero-dependency** pure-Rust Obsidian-style live-preview Markdown engine extracted from [`tuff-live`](../tuff-live).

Usable directly by any Rust UI backend (GPUI, CPUI, iced, ratatui, etc.).

## Modules

- `buffer` — canonical UTF-8 `TextBuffer` with line indexing and Cyrillic/UTF-8 word boundaries.
- `syntax` — `DocumentSyntax`, `LineKind`, `InlineSpan`, `CalloutKind`, `TableAlign`, `scan_inlines`, `parse_table_cells`.
- `projection` — bidirectional `doc_byte <-> visual_byte` live-preview projection (`project_line`, `RevealPolicy`, `LineProjection`, `ProjectionContext`).
- `highlight` — zero-dependency fenced-code tokenizer (`tokenize_code_line`, `CodeToken`, `CodeTokenKind`).
- `editing` — shared smart-editing helpers (`smart_newline_edit`, `toggle_checkbox_edit`, `outdent_remove_len`, `is_list_line`).
- `history` — bounded undo/redo snapshot stack with edit grouping (`EditHistory`, `HistorySnapshot`).

## Usage

```toml
[dependencies]
tuff-live-core = { git = "https://github.com/12sorry/tuff", package = "tuff-live-core" }
```

## Checks & Tests

```sh
cargo tree -p tuff-live-core
cargo test -p tuff-live-core
```

## License

MIT
