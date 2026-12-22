# tuff-live

Standalone Obsidian-style live-preview Markdown editor widget for [GPUI](https://gpui.rs) (`gpui-kit`), with **zero dependency on `mdpad-core`**.

Built around a single canonical UTF-8 buffer and the zero-dependency pure-Rust [`tuff-live-core`](../tuff-live-core) engine (`buffer`, `syntax`, `projection`, `highlight`, `editing`, `history`), re-exported by `tuff-live` and rendered via `gpui::list` + `WrappedLine` + `EntityInputHandler`.

## Features

- **Pure-Rust syntax & projection engine** (re-exported from zero-dependency [`tuff-live-core`](../tuff-live-core)):
  - ATX headings (`1..=6`), quotes (including nested and `- >`), ordered/unordered lists, interactive task checkboxes (`- [ ]` / `- [x]`), horizontal rules, fenced code blocks (unclosed-EOF safe, collapsed fences with language badge).
  - Inline spans: `***`/`**`/`*`/`__`/`_`, `~~strike~~`, multi-backtick `` `code` ``, `==highlight==`, `[links](url)` with balanced parentheses, `[[wikilink|alias]]`, `![alt](url)` / `![[image|width]]`, `\` escapes.
  - Display math (`$$ ... $$`, single-line `$$expr$$`) and inline math (`$expr$`, skipping currency like `$5 and $10`).
  - Native **GFM pipe tables** with column alignments (`:---`, `:---:`, `---:`), escaped pipes `\|`, backtick cells, inline Markdown formatting, and click-to-edit per cell.
  - **Obsidian callouts** (`> [!NOTE]`, `[!TIP]`, `[!WARNING]`, `[!CAUTION]`, `[!INFO]`, `[!IMPORTANT]`, `[!QUOTE]`): colored accent bar, tinted background, localized uppercase default labels via `LiveTheme::callout_labels` (EN/RU), unfolding to raw syntax when active or in `AlwaysRaw`.
  - **Inline `<svg>...</svg>` blocks** (single-line and multi-line, unclosed-EOF safe, rendered via `BlockWidgetProvider`).
- **User-selectable reveal policies (`RevealPolicy`)**:
  - `PerSpan` — Obsidian-style (reveal only the span touched by the caret/selection).
  - `PerLine` — reveal all inline syntax on the active line (including links, wikilinks, highlights).
  - `AlwaysRaw` — source mode (all markers visible and dimmed).
- **Editing & UX**:
  - Built-in optional **Undo/Redo** (`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`, toggleable via `set_builtin_history(false)` when a host manages its own history).
  - Double-click (word, Cyrillic/UTF-8 aware) and triple-click (line) mouse selection.
  - `PageUp` / `PageDown` (with `Shift`), `Ctrl+Delete` (delete word forward), smart `Enter` list/task continuation (and empty-item exit), `Tab` / `Shift+Tab` list indent/outdent (`set_smart_lists`).
  - `read-until-focus` latch (inactive document renders cleanly until focused once).
  - Mouse-drag freeze (syntax does not shift under the pointer while selecting).
  - Full-pane mouse capture and window-level drag selection with `LiveEditor::content_column(width, centered)` and `content_padding(horizontal, vertical)` (zero dead zones around centered text columns).
  - `Ctrl`/`Cmd`-hover pointer cursor and URL tooltip on links and `[[wikilinks]]`.
  - IME composing guard (`EntityInputHandler`, full UTF-8 <-> UTF-16 conversion for Cyrillic/CJK/emoji).
  - Search-aware reveal (`set_search_highlights`).
  - Soft-wrap measured layout (`request_measured_layout` with per-frame `WrappedLine` cache).
  - Pluggable code highlighting (`CodeHighlighter` trait) with a built-in zero-dependency `BasicCodeHighlighter` (Rust, Python, JS/TS, Go, C/C++, Shell, SQL, JSON/TOML/YAML).
  - Host modal-editor primitives (`set_readonly`, `set_block_cursor`, `set_selections`, `caret_override`, `scroll_to_line_align`, `visible_line_range`).
- **Extensible block widgets (`BlockWidgetProvider`)**:
  - Hosts can plug in images, WASM math renderers, diagrams, or custom fenced code block widgets with async `widget_revision()` invalidation and click/keyboard unfolding.

## Installation (from workspace git repo)

```toml
[dependencies]
tuff-live = { git = "https://github.com/12sorry/tuff", package = "tuff-live" }
```

## Quickstart

```rust
use gpui_kit::*;
use tuff_live::{LiveEditor, LiveEditorState, LiveTheme, RevealPolicy};

let editor = cx.new(|cx| {
    let mut state = LiveEditorState::new("# Hello **tuff-live**\n\n- [ ] Try live preview", cx);
    state.set_reveal_policy(RevealPolicy::PerSpan, cx);
    state.set_theme(LiveTheme::tuff_dark(), cx);
    state
});

// Inside Render::render:
LiveEditor::new(editor.clone())
```

### Events (`LiveEvent`)

- `LiveEvent::Change` — document text changed.
- `LiveEvent::CursorMoved` — caret or selection changed.
- `LiveEvent::CheckboxToggled { offset, checked }` — checkbox toggled without moving the caret.
- `LiveEvent::LinkClicked { url, is_wikilink }` — Ctrl/Cmd-click on a link or wikilink.

## Performance

Measured in `--release` via `examples/bench_live.rs` on a 200 KiB / 5,523-line Markdown document:

- Full parse: **~657 µs**
- 60-line viewport projection: **~9.5 µs**

## Running demo & tests

```sh
cargo run -p tuff-live --example demo
cargo run --release -p tuff-live --example bench_live
cargo test -p tuff-live
```

## License

MIT
