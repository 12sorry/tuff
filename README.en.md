# tuff

[Русский](./README.md) | **English**

A small native Markdown editor with live GPU-rendered GFM preview. Built with [GPUI](https://gpui.rs) and [GPUI Kit](https://gpui-kit.com).

> **Disclaimer.** Built for personal use with heavy help from AI. No claims to clean architecture, no promised support, and no attempt to sell this to anyone. Use at your own risk; if AI-written code makes you mad, just close the tab.
>
> In spirit this is **WTFPL — Do What The Fuck You Want To Public License**: do whatever you want with it, no complaints accepted. Formally, the repo carries an [MIT](./LICENSE) license.

For compatibility, the binary and config/data directories still use `mdpad` (`/usr/bin/mdpad`, `~/.config/mdpad`, `~/.local/share/mdpad`) so existing configs, themes, and plugins keep working.

## Features

- **Three modes (`EDIT`, `SPLIT`, `READ`)** with scroll sync. `EDIT` defaults to a custom Obsidian-style **Live Preview** (standalone reusable crate [`tuff-live`](./crates/tuff-live/README.md)) with selectable syntax reveal (`PerSpan` / `PerLine` / `AlwaysRaw`), native GFM tables, Obsidian callouts (`[!NOTE]`, `[!TIP]`, `[!WARNING]`, `[!CAUTION]`, etc.), inline `<svg>`, images, math, WASM code blocks, `Ctrl+Click` links/`[[wikilinks]]` with URL tooltips, and full Vim support. The toolbar includes the expanded formatting/insert tools plus `LIVE`/`SRC` and `SPAN`/`LINE`/`RAW` toggles. Task checkboxes are clickable in both Live Preview and `READ`.
- **Obsidian-style vault**: folder/note tree in the sidebar with create, rename, duplicate, drag-and-drop, and delete to `<vault>/.trash` (or permanent delete if configured).
- **Search and quick jump**: quick switcher (`Ctrl+P`), in-document search (`Ctrl+F` or `/` and `?` in Vim with live highlights across all modes), and full-text vault search (`Ctrl+Shift+F`, `Space /`, `:grep`).
- **Vim mode & unified non-Vim Undo**: full Vim layer with Cyrillic keymap (`langmap`), or regular editing with unified `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` (covering typing, formatting, and preview checkboxes).
- **4-tab Settings** ("Editor", "Appearance", "Plugins", "Advanced"): vault folder, fonts, document size, UI language (`ru` / `en`), themes, and modules. Changes apply immediately and save to `config.toml`.
- **Conflict-safe autosave & drafts**: `draft.json` is written atomically at most once every 250 ms. If a file is modified externally on disk, the editor pauses autosave and asks whether to overwrite, reload, or save as.
- **No-nonsense images**: local files, vault-wide attachment lookup, `data:image/...`, Obsidian `![[file.png]]` embeds, and inline `<svg>...</svg>` blocks. Clipboard paste (`Ctrl+V`) and drag-and-drop copy files into `<vault>/assets/`.
- **Hot-reloaded themes & layouts**: light/dark palettes, built-in `tuff` and `hud` presets, plus custom `layout.json` or `themes/<name>/` folders picked up live in about a second.
- **WASM plugins (ABI v2)**: `wasmi` sandbox with fuel and memory limits, supporting status bar widgets, sidebar panels, math rendering, and custom fenced code blocks.

## Reusable crate `tuff-live`

The Live Preview engine lives in a standalone crate [`crates/tuff-live`](./crates/tuff-live/README.md) with zero dependency on `mdpad-core` (built-in Undo/Redo, GFM tables, callouts, inline `<svg>`, code highlighting, `Ctrl`-hover URL tooltip, IME, `PerSpan`/`PerLine`/`AlwaysRaw`). You can depend on it directly from this repo:

```toml
[dependencies]
tuff-live = { git = "https://github.com/12sorry/tuff", package = "tuff-live" }
```

## Running & Installing

### Dependencies

- Vulkan-capable GPU (tested on AMD Radeon under Wayland / niri; works on X11 via XWayland too).
- GTK 3 for native file dialogs (`libgtk-3-dev` / `gtk3`).
- `Noto Sans` and `JetBrains Mono` system fonts.
- Rust `1.99.1` (pinned in `rust-toolchain.toml`).

### Run from source

```sh
cargo run -p mdpad --release
```

Or open a file directly:

```sh
cargo run -p mdpad --release -- ~/notes/ideas.md
```

The release binary ends up at `target/release/mdpad`.

### Arch / CachyOS package

Everything for packaging lives in `packaging/` (`PKGBUILD`, `tuff.desktop`, `tuff.svg`). It installs `/usr/bin/mdpad`, `tuff.desktop`, `tuff.svg`, and the license under `/usr/share/licenses/tuff/`. Repository: <https://github.com/12sorry/tuff>.

```sh
cd /path/to/tuff
git archive --prefix=tuff-0.1.0/ -o packaging/tuff-0.1.0.tar.gz HEAD
cd packaging
makepkg -si
```

If Rust is installed via `rustup` rather than a distro package, `pacman` won't see it, so run `makepkg -si --nodeps`. When bumping the version, update both `[workspace.package] version` in `Cargo.toml` and `pkgver` in `packaging/PKGBUILD`.

### Local install without a package manager

```sh
cargo build -p mdpad --release
install -Dm755 target/release/mdpad ~/.local/bin/mdpad
install -Dm644 packaging/tuff.svg ~/.local/share/icons/hicolor/scalable/apps/tuff.svg
install -Dm644 packaging/tuff.desktop ~/.local/share/applications/tuff.desktop
```

For a local install, adjust `Exec=` and `TryExec=` in the `.desktop` file to point to your binary. The desktop entry sets `MimeType=text/markdown;text/x-markdown;` and `StartupWMClass=tuff` so `.md` files open cleanly and your dock doesn't show a duplicate icon.

## Keybindings

| Shortcut | Action |
| --- | --- |
| `Ctrl + O` | Open file |
| `Ctrl + Shift + O` | Open vault folder |
| `Ctrl + S` / `Ctrl + Shift + S` | Save / Save as |
| `Ctrl + P` | Quick note switcher |
| `Ctrl + F` / `Ctrl + Shift + F` | Find in note / search vault (non-Vim) |
| `Ctrl + Z` / `Ctrl + Shift + Z` / `Ctrl + Y` | Undo / redo (non-Vim) |
| `Ctrl + B` / `Ctrl + I` / `Ctrl + K` | Bold / italic / link |
| `Ctrl + E` | Toggle sidebar |
| `Ctrl + Shift + E` | Toggle Live Preview / Source mode (Vim: `Space E` / `Space l`) |
| `Ctrl + 1` / `2` / `3` | Switch to `EDIT` / `SPLIT` / `READ` |
| `Ctrl + H` / `Ctrl + L` | Focus sidebar / return to editor |

The sidebar supports arrow keys and Vim navigation (`j`/`k`, `h`/`l`, `g`/`G`, `Enter`, `q` or `Esc` to return to the editor), neo-tree-style shortcuts, and a right-click context menu:

- `a` / `A`: new note / new folder
- `r`: rename (double-click works too)
- `d`: delete (with confirmation)
- `c`: duplicate nearby
- `y` / `x` / `p`: copy / cut / paste node
- `Y`: copy path to clipboard
- `R`: refresh tree

## Vim Mode

Enable it in Settings ("Editor") or in `config.toml`:

```toml
[editor]
vim = true
j_k_visual = true   # j/k by visual lines (false: logical lines)
```

Supported:
- **Modes**: `i I a A o O`, `R`, `v`, `V`, `Ctrl+v` (block visual), `:`, `/`, `?`, `Esc`, `Ctrl+[`. Block caret in Normal/Visual, line caret in Insert.
- **Motions & operators**: `h j k l`, `w W b B e E`, `ge gE`, `0 ^ $`, `gg G`, `%`, `{ }`, `( )`, `|`, `+ -`, `f F t T ; ,`, `H M L`, `gj gk`, `Ctrl+d/u/f/b`, `zz/zt/zb`, `x X s S`, `d/y/c`, `p/P`, `r`, `~`, `J`, `>>`/`<<`, `gU/gu/g~`, `gq`, `=`, `u`, `Ctrl+r`, forced motions (`dv{motion}`, `dV{motion}`), `curswant`.
- **Text objects, marks, macros & repeat**: `iw/aw`, `iW/aW`, `i"/i'/i\``, `i(/i[/i{/i<`, `ip/ap`, `is/as`, `it/at` (with counts like `d2iw`), registers (`"`, `0`, `1–9`, `-`, `a–z`, `A–Z`, `_`, `"+`, `"*`), marks (`m{a-z}`, `` `a ``, `'a`, `gv`), macros (`q{reg}...q`, `@{reg}`, `@@`), dot `.`.
- **Search & commands**: `/`, `?`, `n`, `N`, `*`, `#`, `:noh`, `:grep`, `:w`, `:wq`, `:q`, `:q!`, `:e`, `:N`, `:set wrap/nowrap`, `:set ignorecase`, `:s/old/new/g`, `:%s/old/new/g`, `:sort`.
- **Cyrillic layout & clipboard**: Russian keys map to their physical positions (`Ф/Г/Д` act as `F/G/D`, `ё` as `` ` ``). `p`/`P` fall back to the system clipboard when the register is empty; `"+y`/`"+p` read/write it explicitly. `Space e` toggles the sidebar in both editor and read mode.

Not supported: splits, tabs, buffers, folding, and LSP commands. `gq` wraps at 80 columns, and `=` is a no-op.

## Config, Themes & Images

On first launch, files are created under `$XDG_CONFIG_HOME/mdpad/` (defaults to `~/.config/mdpad/`):

```text
config.toml   # core settings, modules, status bar, keymap
theme.toml    # light and dark palettes
layout.json   # optional window layout
themes/       # folder-based themes (colors.toml + layout.toml)
plugins/      # WASM plugins
icons/        # custom SVGs overriding built-in icons
```

Example `config.toml` sections:

```toml
[status]
left = ["settings"]
right = ["state", "note", "words"]

[keymap]
toggle_sidebar = "ctrl-shift-e"

[toolbar]
items = ["bold", "italic", "divider", "list", "quote"]

[layout]
sidebar_width = 300.0
sidebar_side = "right"
toolbar_position = "bottom"
status_position = "top"
split_ratio = 0.6
window_width = 1200.0
window_height = 820.0
window_mode = "windowed"   # windowed | maximized | fullscreen
content_align = "left"     # left | center | full
preview_max_width = 760.0
transition_ms = 220.0      # layout/theme transition, 0 disables

[editor]
vim = true
autosave = true
autosave_ms = 1500

[vault]
delete = "trash"           # trash | permanent

[ui]
language = "ru"            # "ru" | "en"
font_size = 13.0
small_size = 11.0
mono_font_size = 13.5

[images]
base = "note"              # note | vault | custom
custom_base = ""
assets_dir = "assets"
```

Themes live in `~/.config/mdpad/themes/<name>/` (`colors.toml` + `layout.toml`), with the active theme name stored in `theme`. Saving theme or config files reloads the UI automatically in about a second. See [examples/tuff/DESIGN.md](./examples/tuff/DESIGN.md) and [examples/hud/README.md](./examples/hud/README.md) for layout and preset details.

Drafts are stored in `$XDG_DATA_HOME/mdpad/draft.json` (usually `~/.local/share/mdpad/draft.json`). A corrupt draft is renamed to `draft.json.corrupt-<unix>` instead of being overwritten.

## WASM Plugins

Plugins live in `~/.config/mdpad/plugins/<name>/` (with `manifest.toml` and `.wasm`/`.wat`) or can be installed from **Settings → Plugins** ("Install file…" / "Install folder…"). Enable them via the UI or under `[modules] enabled` as `wasm.<name>`.

ABI v2 sandbox:
- 100M instructions per call (`FUEL_PER_CALL`), 16 MiB linear memory, 1 MiB max response;
- WASI, filesystem access, and arbitrary networking are blocked;
- ABI 2 guests can import safe `"mdpad"` host functions (`now_ms`, `log`, `kv_get`/`kv_set` in `~/.local/share/mdpad/plugin-data/<id>.json`, and `http_get` restricted to domains listed in `[permissions] http`);
- supports status bar widgets, sidebar panels, math rendering (`math` / `math_render`), and custom fenced code blocks (`code_blocks` + `render_block`).

Examples are in `examples/plugins/formula/` (WAT) and `plugins/` (`wordcount`, `counter`, `outline`, `weather`). Developer docs (in Russian): [PLUGINS.md](./PLUGINS.md), [docs/plugins.md](./docs/plugins.md), and [ARCHITECTURE.md](./ARCHITECTURE.md).

## Limitations

- Remote `http(s)://` images are not fetched in preview (a placeholder with the URL is shown instead; download them into `<vault>/assets/` if needed).
- Bold text in preview depends on whether GPUI resolves a bold face for the configured font; otherwise it falls back to theme coloring.
- UI flows are verified with headless GPUI tests (no display or GPU); actual pixels are checked visually.

## Layout, Checks & License

```text
Cargo.toml                 workspace
crates/
  mdpad-core/              kernel: MdPad, slots, commands, config, drafts, themes, settings
  mdpad-app/               binary: window setup and module wiring
  mdpad-mod-toolbar/       formatting toolbar
  mdpad-mod-editor/        editor
  mdpad-mod-preview/       Markdown preview
  mdpad-mod-sidebar/       vault tree
  mdpad-mod-status/        status bar items
  mdpad-mod-wasm/          WASM plugin host (wasmi)
  mdpad-modules/           composition root for built-in modules
plugins/                   example WASM plugins (wordcount, counter, outline, weather)
```

Run formatting, `clippy`, all workspace tests (including headless UI), and `wasm32` plugin builds locally:

```sh
./scripts/check.sh
```

Changelog (in Russian): [CHANGELOG.md](./CHANGELOG.md).

Icons are from [material-design-icons](https://github.com/google/material-design-icons) (outlined, Apache 2.0, see `crates/mdpad-core/assets/icons/LICENSE`). Formally licensed under [MIT](./LICENSE), with the caveats noted at the top.
