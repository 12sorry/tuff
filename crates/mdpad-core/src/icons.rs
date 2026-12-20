//! Material Design icons, embedded into the binary.
//!
//! Source: `material-design-icons` (Action / Navigation / Content / Editor /
//! File / Image sets), outlined style, 24 px viewBox.

use gpui_kit::component::theme::ThemeColor;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Panel,
    Settings,
    Refresh,
    Add,
    Remove,
    Folder,
    FolderOpen,
    FolderAdd,
    Note,
    Edit,
    Split,
    Preview,
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    Heading,
    Link,
    Wikilink,
    Code,
    Quote,
    Callout,
    List,
    Task,
    CodeBlock,
    Math,
    Table,
    Rule,
    CheckBox,
    CheckBoxBlank,
    ChevronRight,
    ChevronDown,
}

impl Icon {
    /// Every variant, in declaration order.
    ///
    /// `tests/glyph_coverage.rs` walks this list, so a new icon must be added
    /// here too — that test asserts the length as a tripwire.
    pub const ALL: [Icon; 32] = [
        Icon::Panel,
        Icon::Settings,
        Icon::Refresh,
        Icon::Add,
        Icon::Remove,
        Icon::Folder,
        Icon::FolderOpen,
        Icon::FolderAdd,
        Icon::Note,
        Icon::Edit,
        Icon::Split,
        Icon::Preview,
        Icon::Bold,
        Icon::Italic,
        Icon::Strikethrough,
        Icon::Highlight,
        Icon::Heading,
        Icon::Link,
        Icon::Wikilink,
        Icon::Code,
        Icon::Quote,
        Icon::Callout,
        Icon::List,
        Icon::Task,
        Icon::CodeBlock,
        Icon::Math,
        Icon::Table,
        Icon::Rule,
        Icon::CheckBox,
        Icon::CheckBoxBlank,
        Icon::ChevronRight,
        Icon::ChevronDown,
    ];

    /// Stable file name used for user overrides in `~/.config/mdpad/icons`.
    pub fn name(self) -> &'static str {
        match self {
            Icon::Panel => "panel",
            Icon::Settings => "settings",
            Icon::Refresh => "refresh",
            Icon::Add => "add",
            Icon::Remove => "remove",
            Icon::Folder => "folder",
            Icon::FolderOpen => "folder_open",
            Icon::FolderAdd => "folder_add",
            Icon::Note => "note",
            Icon::Edit => "edit",
            Icon::Split => "split",
            Icon::Preview => "preview",
            Icon::Bold => "bold",
            Icon::Italic => "italic",
            Icon::Strikethrough => "strikethrough",
            Icon::Highlight => "highlight",
            Icon::Heading => "heading",
            Icon::Link => "link",
            Icon::Wikilink => "wikilink",
            Icon::Code => "code",
            Icon::Quote => "quote",
            Icon::Callout => "callout",
            Icon::List => "list",
            Icon::Task => "task",
            Icon::CodeBlock => "code_block",
            Icon::Math => "math",
            Icon::Table => "table",
            Icon::Rule => "rule",
            Icon::CheckBox => "check_box",
            Icon::CheckBoxBlank => "check_box_blank",
            Icon::ChevronRight => "chevron_right",
            Icon::ChevronDown => "chevron_down",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Icon::Panel => include_bytes!("../assets/icons/panel.svg"),
            Icon::Settings => include_bytes!("../assets/icons/settings.svg"),
            Icon::Refresh => include_bytes!("../assets/icons/refresh.svg"),
            Icon::Add => include_bytes!("../assets/icons/add.svg"),
            Icon::Remove => include_bytes!("../assets/icons/remove.svg"),
            Icon::Folder => include_bytes!("../assets/icons/folder.svg"),
            Icon::FolderOpen => include_bytes!("../assets/icons/folder_open.svg"),
            Icon::FolderAdd => include_bytes!("../assets/icons/create_new_folder.svg"),
            Icon::Note => include_bytes!("../assets/icons/note.svg"),
            Icon::Edit => include_bytes!("../assets/icons/edit.svg"),
            Icon::Split => include_bytes!("../assets/icons/split.svg"),
            Icon::Preview => include_bytes!("../assets/icons/preview.svg"),
            Icon::Bold => include_bytes!("../assets/icons/bold.svg"),
            Icon::Italic => include_bytes!("../assets/icons/italic.svg"),
            Icon::Strikethrough => include_bytes!("../assets/icons/strikethrough.svg"),
            Icon::Highlight => include_bytes!("../assets/icons/highlight.svg"),
            Icon::Heading => include_bytes!("../assets/icons/heading.svg"),
            Icon::Link => include_bytes!("../assets/icons/link.svg"),
            Icon::Wikilink => include_bytes!("../assets/icons/wikilink.svg"),
            Icon::Code => include_bytes!("../assets/icons/code.svg"),
            Icon::Quote => include_bytes!("../assets/icons/quote.svg"),
            Icon::Callout => include_bytes!("../assets/icons/callout.svg"),
            Icon::List => include_bytes!("../assets/icons/list.svg"),
            Icon::Task => include_bytes!("../assets/icons/task.svg"),
            Icon::CodeBlock => include_bytes!("../assets/icons/code_block.svg"),
            Icon::Math => include_bytes!("../assets/icons/math.svg"),
            Icon::Table => include_bytes!("../assets/icons/table.svg"),
            Icon::Rule => include_bytes!("../assets/icons/rule.svg"),
            Icon::CheckBox => include_bytes!("../assets/icons/check_box.svg"),
            Icon::CheckBoxBlank => include_bytes!("../assets/icons/check_box_blank.svg"),
            Icon::ChevronRight => include_bytes!("../assets/icons/chevron_right.svg"),
            Icon::ChevronDown => include_bytes!("../assets/icons/chevron_down.svg"),
        }
    }
}

/// Every character the mono UI may draw as text, verified against the font the
/// app configures by default (`config::UiConfig::mono_font_family` is
/// `"JetBrains Mono"`, `config.rs`).
///
/// Evidence, per codepoint, with fontconfig:
///
/// ```sh
/// fc-list --format='%{family}\n' ':charset=25B8' | grep -ci jetbrains   # 56
/// ```
///
/// A `0` means no JetBrains face carries that codepoint; every character below
/// returned a non-zero count (56 with the command above on this box, 128 lines
/// through `--format='%{family}\n'`, which prints one line per face). That is how
/// `↻ U+21BB`, `↺ U+21BA`, `▣ U+25A3`, `▤ U+25A4`, `▢ U+25A2`, `✎ U+270E`,
/// `⚙ U+2699` and `⇄ U+21C4` turned out to be missing — they are *not* usable
/// cell glyphs, only characters that a desktop fallback chain happens to draw in
/// another font's metrics (or tofu on a minimal system).
///
/// `crates/mdpad-core/tests/glyph_coverage.rs` keeps this list honest: it asserts
/// [`glyph_char`] only returns a listed character and, where fontconfig is
/// installed, re-queries the configured family per codepoint so the constant
/// cannot drift from the font. A user who switches `mono_font_family` to a font
/// with a narrower cmap can still see tofu — that is documented behaviour.
pub const MONO_GLYPH_COVERAGE: &[char] = &[
    // Markdown syntax the format buttons insert: the tuff toolbar is text-only
    // (`DESIGN.md` §3), so `glyph_char` returns the mark itself.
    'B', 'E', 'I', 'S', '=', 'H', '@', '[', '`', '>', '!', '{', '∑', '┼', '—',
    // Geometric set: chevrons, add/remove, the three panes, squared plus for a
    // new folder, checkbox pair, filled dial (settings;
    // the thin ring was unreadable at 16px), return arrow (refresh).
    '▸', '▾', '+', '×', '◧', '◨', '◫', '⊞', '■', '□', '◉', '↩', '•',
    // Drawn outside `glyph_char`, same font: the preview task tick and the
    // settings warning mark.
    '✓', '⚠',
];

/// The character that stands in for `icon` when `ui.glyph_icons` is on.
///
/// The tuff set — `▸ ▾ + × ↩ ◧ ⊞ •` (`examples/tuff/DESIGN.md` §3,
/// «Кнопка-глиф») — covers the tree and the header actions. The format buttons
/// have no glyph there: the same design says the toolbar is text-only, so they
/// take the Markdown syntax they insert.
///
/// Every return value is in [`MONO_GLYPH_COVERAGE`]. The tuff draft asked for
/// `↻ ▣ ▤ ▢ ✎ ⚙`, but JetBrains Mono has none of those, so each action took the
/// closest character the font *does* draw, staying inside the same
/// squares/chevrons/bullets language:
///
/// | action | draft | now | why |
/// |---|---|---|---|
/// | refresh | `↻` | `↩` | the font has no rotating arrow; an arrow coming back into the app is the closest "read it from disk again" |
/// | panel | `▣` | `◧` | half-filled square = the pane on the left, which is what the toggle shows/hides |
/// | preview | `▤` | `◨` | the same square on the other side: the preview pane alone, partner of `◧` |
/// | split | `◫` | `◫` | already covered, unchanged |
/// | folder / folder open | `▣` / `▤` | `▸` / `▾` | the tree's own collapsed/expanded chevrons (`DESIGN.md` §3, «Список / дерево») |
/// | new folder | `▣` | `⊞` | squared plus = "one more container", distinct from plain `+` for a note |
/// | settings | `⚙` | `◎` | no gear in the font; a concentric ring reads as a dial/knob |
/// | edit / rename | `✎` | `▎` | no pencil in the font; the block caret is tuff's own cursor (`DESIGN.md` §2 `cursor_width`) |
/// | checkbox / blank | `▣` / `▢` | `■` / `□` | filled/empty square, same 1 px, no-fill language |
pub fn glyph_char(icon: Icon) -> &'static str {
    match icon {
        Icon::Bold => "B",
        Icon::Italic => "I",
        Icon::Strikethrough => "S",
        Icon::Highlight => "=",
        Icon::Heading => "H",
        Icon::Link => "@",
        Icon::Wikilink => "[",
        Icon::Code => "`",
        Icon::Quote => ">",
        Icon::Callout => "!",
        Icon::List => "•",
        Icon::Task => "✓",
        Icon::CodeBlock => "{",
        Icon::Math => "∑",
        Icon::Table => "┼",
        Icon::Rule => "—",
        Icon::Edit => "E",
        Icon::Split => "◫",
        Icon::Preview => "◨",
        Icon::Panel => "◧",
        Icon::Settings => "◉",
        Icon::Refresh => "↩",
        Icon::Add => "+",
        Icon::Remove => "×",
        Icon::Folder => "▸",
        Icon::FolderAdd => "⊞",
        Icon::FolderOpen => "▾",
        Icon::Note => "•",
        Icon::CheckBox => "■",
        Icon::CheckBoxBlank => "□",
        Icon::ChevronRight => "▸",
        Icon::ChevronDown => "▾",
    }
}

/// Per-glyph optical correction for the text fallback icons.
///
/// A monospace cell is centred by its *line box*, but the ink of a backtick,
/// a bullet or an em dash does not fill that box the way `B`/`I`/`H` do. In
/// Tuff's text-only toolbar those three are visibly smaller than their
/// neighbours (visual matrix D3), and the filled dial used for Settings is
/// thin at status size (D4). The correction scales the glyph's *text* inside
/// the same pinned `size`×`size` slot and, where needed, nudges the ink to the
/// optical centre or switches to the font's bold face. The slot, its line
/// height and therefore the toolbar/status geometry never change.
///
/// Em dash is already full width: widening it would bleed into the next
/// button, so it gets weight instead of scale. The bullet is shared by
/// `Icon::List` (toolbar) and `Icon::Note` (tree); only the toolbar mark is
/// corrected — the tree's 14px dot is already at a readable size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphOptics {
    /// Multiplier applied to `text_size`, never to the slot's own size.
    pub scale: f32,
    /// Visual offset of the ink inside the slot, in px (positive = down).
    pub dy: f32,
    /// Use the mono family's bold face (the dash stroke is 2px at 16px).
    pub bold: bool,
}

impl GlyphOptics {
    pub const NEUTRAL: Self = Self {
        scale: 1.0,
        dy: 0.0,
        bold: false,
    };

    /// Largest correction allowed. Keeps `text_size` inside a sensible range
    /// even if a future glyph joins the corrected set.
    pub const MAX_SCALE: f32 = 2.0;
    pub const MAX_DY: f32 = 10.0;
}

/// Optical correction for `icon` in the text-icon path.
pub fn glyph_optics(icon: Icon) -> GlyphOptics {
    match icon {
        // `` ` `` sits in the top quarter of the cell: enlarge and drop it.
        Icon::Code => GlyphOptics {
            scale: 1.8,
            dy: 9.0,
            bold: true,
        },
        // `•` is a 5px dot at 16px; enlarge it in place.
        Icon::List => GlyphOptics {
            scale: 1.9,
            dy: 0.0,
            bold: false,
        },
        // `—` is 15px wide but only 2px tall: bold thickens without widening.
        Icon::Rule => GlyphOptics {
            scale: 1.3,
            dy: 0.0,
            bold: true,
        },
        // The filled dial stands in for the gear the mono font lacks; a small
        // boost makes its ring readable at status-bar size.
        Icon::Settings => GlyphOptics {
            scale: 1.15,
            dy: 0.0,
            bold: false,
        },
        _ => GlyphOptics::NEUTRAL,
    }
}

/// Glyph in the same `size`×`size` box the SVG fills.
///
/// The box is pinned, the line box is pinned to it and the glyph is centred,
/// so flipping `ui.glyph_icons` cannot change the toolbar or status height.
/// [`glyph_optics`] may only change the glyph's own text size/weight and its
/// visual offset, never this box. The character comes from [`glyph_char`],
/// which only returns codepoints of [`MONO_GLYPH_COVERAGE`] — the ones the
/// configured mono font actually has (`tests/glyph_coverage.rs`).
pub fn glyph(icon: Icon, size: f32, color: Hsla) -> AnyElement {
    let optics = glyph_optics(icon);
    let mut text = div()
        .text_size(px(size * optics.scale))
        .line_height(px(size))
        .text_color(color);
    if optics.bold {
        text = text.font_weight(FontWeight::BOLD);
    }
    if optics.dy != 0.0 {
        text = text.relative().top(px(optics.dy));
    }
    div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .debug_selector(|| format!("glyph-{}", icon.name()))
        .child(text.child(glyph_char(icon)))
        .into_any_element()
}

/// An SVG element tinted with `color` (the SVG fill follows the text color).
pub fn icon(icon: Icon, size: f32, color: Hsla) -> Svg {
    icon_with(icon.bytes(), size, color)
}

/// Same as [`icon`], from raw SVG bytes (used for user overrides).
pub fn icon_with(data: &[u8], size: f32, color: Hsla) -> Svg {
    svg().data(data).size(px(size)).text_color(color)
}

/// Icon in the muted foreground colour.
pub fn muted(icon_kind: Icon, size: f32, colors: &ThemeColor) -> Svg {
    icon(icon_kind, size, colors.muted_foreground)
}
