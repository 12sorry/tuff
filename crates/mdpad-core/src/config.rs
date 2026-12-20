use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How Markdown syntax markers reveal in Live Preview.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveReveal {
    /// Reveal inline markers only when the cursor touches that span.
    #[default]
    Span,
    /// Reveal every inline marker, link, wikilink, and highlight on the active line.
    Line,
    /// Always show raw Markdown syntax (markers dimmed).
    Raw,
}

impl LiveReveal {
    pub fn to_policy(self) -> tuff_live::RevealPolicy {
        match self {
            Self::Span => tuff_live::RevealPolicy::PerSpan,
            Self::Line => tuff_live::RevealPolicy::PerLine,
            Self::Raw => tuff_live::RevealPolicy::AlwaysRaw,
        }
    }
}

/// User-editable configuration. Everything in here is optional: missing
/// sections and fields fall back to the defaults below.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    /// Use the `tuff-live` Live Preview editor in `Edit` mode (when Vim is off).
    pub live_preview: bool,
    /// Syntax reveal strategy for Live Preview (`span` | `line` | `raw`).
    pub live_reveal: LiveReveal,
    /// Vim-style modal editing in the document editor.
    pub vim: bool,
    /// Make `j`/`k` move by wrapped display rows (like `gj`/`gk`).
    pub j_k_visual: bool,
    /// Write the open note to disk shortly after typing stops.
    pub autosave: bool,
    /// Idle time before an autosave, in milliseconds.
    pub autosave_ms: u64,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            live_preview: true,
            live_reveal: LiveReveal::Span,
            vim: false,
            j_k_visual: true,
            autosave: true,
            autosave_ms: 1500,
        }
    }
}

/// What happens to a note or folder deleted from the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeleteMode {
    /// Move it to `<vault>/.trash`, like Obsidian.
    #[default]
    Trash,
    /// Remove it from disk for good.
    Permanent,
}

/// `[vault]` section: how the note tree treats the filesystem.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultConfig {
    pub delete: DeleteMode,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub status: StatusConfig,
    pub keymap: KeyMap,
    pub modules: ModulesConfig,
    pub layout: LayoutConfig,
    pub ui: UiConfig,
    pub toolbar: ToolbarConfig,
    pub styles: Styles,
    pub preview: PreviewConfig,
    pub images: crate::images::ImagesConfig,
    pub vault: VaultConfig,
    /// Explicit module-to-slot bindings, e.g. `editor = "editor"`.
    pub editor: EditorConfig,
    pub slots: std::collections::BTreeMap<String, String>,
    /// Per-module option values, keyed by module id and option key.
    pub options:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, toml::Value>>,
    /// `[ui]`/`[preview]`/`[layout]` fields the user set by hand.
    ///
    /// The active theme preset layers its own values over the config; these
    /// fields are the exception. They are written back to `config.toml`, so a
    /// user edit survives a reload and switching presets stays reversible.
    #[serde(default, skip_serializing_if = "UserPinned::is_empty")]
    pub pinned: UserPinned,
}

/// Sparse user overrides for the fields a theme preset also manages.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPinned {
    pub ui: crate::themes::UiOverride,
    pub preview: PreviewConfig,
    pub layout: crate::themes::LayoutOverride,
}

impl UserPinned {
    pub fn is_empty(&self) -> bool {
        self.ui.is_empty() && self.preview.is_empty() && self.layout.is_empty()
    }

    /// Layer the pinned values over `config`, after the preset.
    pub fn apply(&self, config: &mut Config) {
        self.ui.apply(&mut config.ui);
        self.preview.apply_to(&mut config.preview);
        self.layout.apply(&mut config.layout);
    }
}

/// Per-surface overrides: colours are `#rrggbb`, empty means "use the theme".
impl Styles {
    /// Fill unset surface fields from a theme, leaving explicit config alone.
    pub fn fill_from(&mut self, over: &Styles) {
        self.toolbar.fill_from(&over.toolbar);
        self.status.fill_from(&over.status);
        self.sidebar.fill_from(&over.sidebar);
        self.preview.fill_from(&over.preview);
        self.editor.fill_from(&over.editor);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Styles {
    pub toolbar: Surface,
    pub status: Surface,
    pub sidebar: Surface,
    pub preview: Surface,
    pub editor: Surface,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Surface {
    pub background: Option<String>,
    pub border: Option<String>,
    pub padding: Option<f32>,
}

impl Surface {
    pub fn fill_from(&mut self, over: &Surface) {
        if self.background.is_none() {
            self.background = over.background.clone();
        }
        if self.border.is_none() {
            self.border = over.border.clone();
        }
        if self.padding.is_none() {
            self.padding = over.padding;
        }
    }
}

/// Reading-mode typography, independent from the editor.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewConfig {
    /// Font family for rendered Markdown; defaults to the document font.
    pub font_family: Option<String>,
    /// Base size for rendered Markdown; defaults to the document size.
    pub font_size: Option<f32>,
    /// Gap between blocks, in `rem` (1 rem = base font size).
    pub paragraph_gap: Option<f32>,
    /// H1 size as a multiple of the body text (`1.0` — headings at body size).
    pub heading_scale: Option<f32>,
    /// Line height multiplier for body text (1.0 — as built in).
    pub line_height: Option<f32>,
    /// Multiplier for math glyph size relative to body text (1.0 — same size).
    pub math_scale: Option<f32>,
    /// Show each heading's Markdown marks (`#`, `##`, …) before its text.
    pub heading_marks: Option<bool>,
    /// Draw a 1 px rule under H1 and H2, in the `hr` token.
    pub heading_rules: Option<bool>,
    /// Draw task-list markers as `[x]` / `[ ]` in the mono font instead of a
    /// checkbox box.
    pub mono_task_markers: Option<bool>,
    /// Set fenced code blocks in the configured mono font family.
    pub mono_code_blocks: Option<bool>,
    /// Set inline code in the configured mono font family.
    pub mono_inline_code: Option<bool>,
}

impl PreviewConfig {
    /// True when no field is set.
    pub fn is_empty(&self) -> bool {
        self.font_family.is_none()
            && self.font_size.is_none()
            && self.paragraph_gap.is_none()
            && self.heading_scale.is_none()
            && self.line_height.is_none()
            && self.math_scale.is_none()
            && self.heading_marks.is_none()
            && self.heading_rules.is_none()
            && self.mono_task_markers.is_none()
            && self.mono_code_blocks.is_none()
            && self.mono_inline_code.is_none()
    }

    /// Copy every `Some` field over `other`; the preset fills the rest.
    pub fn apply_to(&self, other: &mut PreviewConfig) {
        if self.font_family.is_some() {
            other.font_family = self.font_family.clone();
        }
        if self.font_size.is_some() {
            other.font_size = self.font_size;
        }
        if self.paragraph_gap.is_some() {
            other.paragraph_gap = self.paragraph_gap;
        }
        if self.heading_scale.is_some() {
            other.heading_scale = self.heading_scale;
        }
        if self.line_height.is_some() {
            other.line_height = self.line_height;
        }
        if self.math_scale.is_some() {
            other.math_scale = self.math_scale;
        }
        if self.heading_marks.is_some() {
            other.heading_marks = self.heading_marks;
        }
        if self.heading_rules.is_some() {
            other.heading_rules = self.heading_rules;
        }
        if self.mono_task_markers.is_some() {
            other.mono_task_markers = self.mono_task_markers;
        }
        if self.mono_code_blocks.is_some() {
            other.mono_code_blocks = self.mono_code_blocks;
        }
        if self.mono_inline_code.is_some() {
            other.mono_inline_code = self.mono_inline_code;
        }
    }

    /// Pin every field the user changed between `old` and `new`, copying it
    /// into `target` (the user's own config).
    pub fn pin_diff(
        &mut self,
        target: &mut PreviewConfig,
        old: &PreviewConfig,
        new: &PreviewConfig,
    ) {
        if old.font_family != new.font_family {
            self.font_family = new.font_family.clone();
            target.font_family = new.font_family.clone();
        }
        if old.font_size != new.font_size {
            self.font_size = new.font_size;
            target.font_size = new.font_size;
        }
        if old.paragraph_gap != new.paragraph_gap {
            self.paragraph_gap = new.paragraph_gap;
            target.paragraph_gap = new.paragraph_gap;
        }
        if old.heading_scale != new.heading_scale {
            self.heading_scale = new.heading_scale;
            target.heading_scale = new.heading_scale;
        }
        if old.line_height != new.line_height {
            self.line_height = new.line_height;
            target.line_height = new.line_height;
        }
        if old.math_scale != new.math_scale {
            self.math_scale = new.math_scale;
            target.math_scale = new.math_scale;
        }
        if old.heading_marks != new.heading_marks {
            self.heading_marks = new.heading_marks;
            target.heading_marks = new.heading_marks;
        }
        if old.heading_rules != new.heading_rules {
            self.heading_rules = new.heading_rules;
            target.heading_rules = new.heading_rules;
        }
        if old.mono_task_markers != new.mono_task_markers {
            self.mono_task_markers = new.mono_task_markers;
            target.mono_task_markers = new.mono_task_markers;
        }
        if old.mono_code_blocks != new.mono_code_blocks {
            self.mono_code_blocks = new.mono_code_blocks;
            target.mono_code_blocks = new.mono_code_blocks;
        }
        if old.mono_inline_code != new.mono_inline_code {
            self.mono_inline_code = new.mono_inline_code;
            target.mono_inline_code = new.mono_inline_code;
        }
    }
}

/// Toolbar buttons, left to right.
///
/// Known ids: `bold`, `italic`, `strikethrough`, `highlight`, `code`,
/// `heading`, `list`, `task`, `quote`, `callout`, `link`, `wikilink`,
/// `code_block`, `math`, `table`, `rule`, and `divider` for a vertical separator.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolbarConfig {
    pub items: Vec<String>,
}

impl Default for ToolbarConfig {
    fn default() -> Self {
        Self {
            items: [
                "bold",
                "italic",
                "strikethrough",
                "highlight",
                "code",
                "divider",
                "heading",
                "list",
                "task",
                "quote",
                "callout",
                "divider",
                "link",
                "wikilink",
                "code_block",
                "math",
                "table",
                "rule",
            ]
            .iter()
            .map(|id| (*id).to_owned())
            .collect(),
        }
    }
}

/// Narrowest usable sidebar, 200 px.
///
/// A tree row spends `6` left padding + `16` per level + a `14` px icon column
/// and `8` px right padding before the name gets a pixel: at depth 2 that is
/// 66 px of chrome, so 160 px left ~80 px for the name — one word. 200 px
/// keeps a 14 px monosized name of ~18 characters visible, and it is also the
/// `min` in `examples/tuff/DESIGN.md` §2 (200 / 256 / 400, multiples of 8).
pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;

/// Widest sidebar at the minimum window, 400 px.
///
/// The window minimum is 720×480 (`crates/mdpad-app/src/main.rs`); the workspace
/// then has 720 px minus the sidebar to divide between editor and preview.
/// Split mode floors the editor at 120 px, so a 480 px sidebar leaves the
/// preview 119 px and a 520 px one leaves 79 px — below any readable column.
/// 400 px leaves 320 px of workspace (159/160 in Split) and matches the `max`
/// in `examples/tuff/DESIGN.md` §2.
pub const SIDEBAR_MAX_WIDTH: f32 = 400.0;

/// Sizes and proportions, editable without rebuilding.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    pub sidebar_width: f32,
    /// `left` or `right`.
    pub sidebar_side: String,
    /// `top` or `bottom`.
    pub toolbar_position: String,
    /// Draw the toolbar above the editor column instead of the whole window.
    pub toolbar_in_editor: bool,
    /// `top` or `bottom`.
    pub status_position: String,
    /// Editor share of the split view, 0.0..=1.0.
    pub split_ratio: f32,
    pub preview_max_width: f32,
    /// Content column alignment: `left`, `center` or `full`.
    pub content_align: String,
    pub editor_padding: f32,
    /// Startup window size in logical pixels.
    pub window_width: f32,
    pub window_height: f32,
    /// `windowed`, `maximized` or `fullscreen`.
    pub window_mode: String,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            sidebar_width: 248.0,
            sidebar_side: "left".to_owned(),
            toolbar_position: "top".to_owned(),
            toolbar_in_editor: false,
            status_position: "bottom".to_owned(),
            split_ratio: 0.5,
            preview_max_width: 760.0,
            content_align: "left".to_owned(),
            editor_padding: 28.0,
            window_width: 1200.0,
            window_height: 820.0,
            window_mode: "windowed".to_owned(),
        }
    }
}

impl LayoutConfig {
    /// The only pair of sidebar bounds in the program.
    ///
    /// Both writers of `sidebar_width` — the drag handle in `app.rs` and the
    /// `−/+` stepper in `settings.rs` — go through here, so the same setting
    /// cannot land on two different values depending on how it was changed
    /// (they used to clamp to 180..520 and 160..480 respectively).
    pub fn clamp_sidebar_width(width: f32) -> f32 {
        width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    }

    /// Set the width through [`Self::clamp_sidebar_width`].
    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = Self::clamp_sidebar_width(width);
    }
}

/// Typography.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub font_family: String,
    pub mono_font_family: String,
    /// Regular interface text (sidebar, settings labels).
    pub font_size: f32,
    /// Small interface text (status bar, counters, captions).
    pub small_size: f32,
    /// Editor and any monospaced text.
    pub mono_font_size: f32,
    /// Corner radius of controls.
    pub radius: f32,
    pub toolbar_height: f32,
    pub status_height: f32,
    /// Inner padding of panels.
    pub panel_padding: f32,
    /// Fade duration when the layout or theme changes, in milliseconds.
    pub transition_ms: f32,
    /// Draw tree glyphs (`▸ ▾ • ▎`) instead of SVG icons.
    pub glyph_icons: bool,
    /// Interface language: `"ru"` or `"en"`.
    pub language: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            font_family: "Noto Sans".to_owned(),
            mono_font_family: "JetBrains Mono".to_owned(),
            font_size: 13.0,
            small_size: 11.0,
            mono_font_size: 13.5,
            radius: 7.0,
            toolbar_height: 40.0,
            status_height: 34.0,
            panel_padding: 8.0,
            transition_ms: 220.0,
            glyph_icons: false,
            language: "ru".to_owned(),
        }
    }
}

impl UiConfig {
    pub fn lang(&self) -> crate::i18n::Lang {
        crate::i18n::Lang::from_code(&self.language)
    }
    /// Regular interface size.
    pub fn regular(&self) -> f32 {
        self.font_size
    }

    /// Small interface size (status bar, counters, captions).
    pub fn small(&self) -> f32 {
        self.small_size
    }

    /// Icon size in the status bar. Follows the UI size: 11 -> 16, which is what
    /// the hard-coded 16 was, so the default look does not change.
    pub fn status_icon_size(&self) -> f32 {
        (self.small_size + 5.0).round()
    }

    /// Editor size.
    pub fn mono(&self) -> f32 {
        self.mono_font_size
    }
}

/// Modules the host registers at startup.
///
/// Every entry matches a `Module::id()`; removing one disables that part
/// of the application (an empty slot simply renders nothing).
pub const ALL_MODULES: &[&str] = &[
    "toolbar",
    "editor",
    "preview",
    "sidebar",
    "status.panel",
    "status.divider",
    "status.folders",
    "status.notes",
    "status.words",
    "status.chars",
    "status.lines",
    "status.state",
    "status.note",
    "status.modes",
    "status.settings",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    pub enabled: Vec<String>,
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            enabled: ALL_MODULES.iter().map(|id| (*id).to_owned()).collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusConfig {
    /// Status bar items, left to right.
    ///
    /// Known ids: `panel`, `divider`, `folders`, `notes`, `words`, `chars`,
    /// `lines`, `state`, `note`, `modes`, `settings`.
    pub left: Vec<String>,
    /// Status bar items aligned to the right.
    pub right: Vec<String>,
}

impl Default for StatusConfig {
    fn default() -> Self {
        Self {
            left: vec![
                "panel".to_owned(),
                "divider".to_owned(),
                "note".to_owned(),
                "divider".to_owned(),
                "words".to_owned(),
            ],
            right: vec![
                "state".to_owned(),
                "divider".to_owned(),
                "modes".to_owned(),
                "divider".to_owned(),
                "settings".to_owned(),
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyMap {
    pub save: String,
    pub save_as: String,
    pub open: String,
    pub open_folder: String,
    pub bold: String,
    pub italic: String,
    pub link: String,
    pub toggle_sidebar: String,
    pub toggle_live_preview: String,
    pub quick_open: String,
    pub find: String,
    pub search_vault: String,
    pub mode_edit: String,
    pub mode_split: String,
    pub mode_preview: String,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self {
            save: "ctrl-s".to_owned(),
            save_as: "ctrl-shift-s".to_owned(),
            open: "ctrl-o".to_owned(),
            open_folder: "ctrl-shift-o".to_owned(),
            bold: "ctrl-b".to_owned(),
            italic: "ctrl-i".to_owned(),
            link: "ctrl-k".to_owned(),
            toggle_sidebar: "ctrl-e".to_owned(),
            toggle_live_preview: "ctrl-shift-e".to_owned(),
            quick_open: "ctrl-p".to_owned(),
            find: "ctrl-f".to_owned(),
            search_vault: "ctrl-shift-f".to_owned(),
            mode_edit: "ctrl-1".to_owned(),
            mode_split: "ctrl-2".to_owned(),
            mode_preview: "ctrl-3".to_owned(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("mdpad")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

const TEMPLATE_HEADER: &str = "\
# mdpad — пользовательская конфигурация.
# Файл читается при запуске. Правьте смело: всё, что не указано,
# берётся из значений по умолчанию.
#
# Статус-бар задаётся двумя списками. Доступные элементы:
#   panel    — кнопка панели заметок        divider — вертикальный разделитель
#   folders  — количество папок             notes   — количество заметок
#   words    — количество слов              chars   — количество символов
#   lines    — количество строк             note    — имя активной заметки
#   state    — Vim-режим (NORMAL/INSERT/VISUAL) или сохранение
#              modes    — Правка / Сплит / Чтение
#   settings — кнопка настроек
#
# Горячие клавиши — в синтаксисе GPUI: ctrl-s, ctrl-shift-o, alt-1 и т.д.
# Пустая строка отключает сочетание.
#
# Раскладка и типографика — без пересборки.
#
# [editor]
# live_preview = true
# live_reveal = \"span\" # \"span\" | \"line\" | \"raw\"
# vim = false
# j_k_visual = true   # j/k по визуальным строкам (gj/gk); false — по логическим
#
# [layout]
# sidebar_width = 248.0
# sidebar_side = left     # left | right
# toolbar_position = top  # top | bottom
# toolbar_in_editor = false # тулбар над редактором, а не над всем окном
# status_position = bottom # bottom | top
# split_ratio = 0.5
# preview_max_width = 760.0
# content_align = left    # left | center | full
# window_width = 1200.0
# window_height = 820.0
# window_mode = \"windowed\"   # windowed | maximized | fullscreen
# editor_padding = 28.0
#
# [ui]
# language = \"ru\"         # \"ru\" | \"en\"
# font_family = Noto Sans
# mono_font_family = JetBrains Mono
# font_size = 13.0        # обычный текст интерфейса
# small_size = 11.0       # маленький: статус-бар, счётчики, подписи
# mono_font_size = 13.5   # редактор
#
# Явная привязка модулей к слотам (иначе берётся модуль, заявивший слот):
# [slots]
# toolbar = \"toolbar\"
# editor = \"editor\"
# preview = \"preview\"
# sidebar = \"sidebar\"
#
# Настройки модулей лежат в [options.<module id>], например:
# [options.\"status.note\"]
# mono = true
#
# Картинки: база относительных путей и папка для вставленных файлов.
# [images]
# base = note        # note | vault | custom
# custom_base = \"\"   # при base = custom; относительный путь от корня vault
# assets_dir = assets
#
# Типографика режима чтения (по умолчанию — шрифт документа).
# [preview]
# font_family = \"Noto Serif\"
# font_size = 16.0
# paragraph_gap = 0.75
# heading_scale = 1.0     # H1 относительно текста; 1.0 — заголовки как текст
# line_height = 1.3
# math_scale = 1.0        # размер формул относительно текста
# heading_marks = false   # показывать `#` перед заголовком
# heading_rules = false   # линия под H1/H2
# mono_task_markers = false # чеклисты `[x]` / `[ ]` в моноширинном
# mono_code_blocks = false  # блок кода в моноширинном шрифте
# mono_inline_code = false  # inline-код в моноширинном шрифте
#
# Стили поверхностей: цвета в #rrggbb, пусто = из темы.
#
# [styles.toolbar]
# background = \"#e6f0ec\"
# border = \"#2a7f6f\"
# padding = 8.0
#
# [styles.status]
# height задаётся в [ui] status_height
#
# Тулбар: состав и порядок кнопок.
# [toolbar]
# items = [bold, italic, strikethrough, highlight, code, divider, heading, list, task, quote, callout, divider, link, wikilink, code_block, math, table, rule]
#
# Модули: уберите id из списка, чтобы выключить часть приложения.
# Плагины из ~/.config/mdpad/plugins подключаются как wasm.<имя файла>.
# Доступно: toolbar, editor, preview, sidebar, status.panel, status.divider,
# status.folders, status.notes, status.words, status.chars, status.lines,
# status.state, status.note, status.modes, status.settings.

";

impl Config {
    /// Persist the current values back to `config.toml`.
    pub fn option(&self, module: &str, key: &str) -> Option<&toml::Value> {
        self.options.get(module).and_then(|values| values.get(key))
    }

    pub fn option_bool(&self, module: &str, key: &str, default: bool) -> bool {
        self.option(module, key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(default)
    }

    pub fn option_f32(&self, module: &str, key: &str, default: f32) -> f32 {
        self.option(module, key)
            .and_then(|value| {
                value
                    .as_float()
                    .or_else(|| value.as_integer().map(|v| v as f64))
            })
            .map(|value| value as f32)
            .unwrap_or(default)
    }

    pub fn option_text(&self, module: &str, key: &str, default: &str) -> String {
        self.option(module, key)
            .and_then(toml::Value::as_str)
            .unwrap_or(default)
            .to_owned()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let fresh: toml_edit::DocumentMut = body
            .parse()
            .map_err(|error| std::io::Error::other(format!("{error}")))?;
        let raw = fs::read_to_string(&path).unwrap_or_else(|_| TEMPLATE_HEADER.to_owned());
        let mut doc: toml_edit::DocumentMut = raw.parse().unwrap_or_default();
        for (key, value) in fresh.iter() {
            // Update in place where possible: the comment block that precedes a
            // table or a key lives in its decor, and replacing the node would
            // drop the user's comments on every save.
            if let (Some(toml_edit::Item::Table(old)), toml_edit::Item::Table(new)) =
                (doc.get_mut(key), value)
            {
                let prune_missing = matches!(key, "pinned" | "slots" | "options" | "styles");
                merge_table(old, new, prune_missing);
                continue;
            }
            if let (Some(toml_edit::Item::Value(old)), toml_edit::Item::Value(new)) =
                (doc.get_mut(key), value)
            {
                let decor = old.decor().clone();
                *old = new.clone();
                *old.decor_mut() = decor;
                continue;
            }
            doc.insert(key, value.clone());
        }
        // Remove managed tables that are now empty: leftover `[pinned]`,
        // `[slots]`, `[options]` entries pollute the user's config.
        for table in ["pinned", "slots", "options"] {
            if let Some(toml_edit::Item::Table(t)) = doc.get(table) {
                if t.is_empty() {
                    doc.remove(table);
                }
            }
        }
        crate::fsx::write_atomic(&path, doc.to_string())
    }

    /// Read `config.toml` without the active preset.
    ///
    /// This is the user's own file: `[ui]`/`[preview]`/`[layout]` hold the
    /// values they wrote, and [`Self::pinned`] names the fields they set by
    /// hand. [`Self::apply_theme`] layers the preset and those pins on top.
    pub fn load_user() -> Self {
        Self::load_user_checked().0
    }

    /// Like [`Self::load_user`], also returning a warning if `config.toml`
    /// could not be parsed (after backing up the corrupt file).
    pub fn load_user_checked() -> (Self, Option<String>) {
        crate::themes::ensure_setup();
        let path = config_path();
        if !path.exists() {
            let _ = write_default(&path);
        }
        let mut warning = None;
        let mut config: Config = match fs::read_to_string(&path) {
            Ok(raw) => match toml::from_str(&raw) {
                Ok(parsed) => parsed,
                Err(error) => {
                    let backup = backup_corrupt_config(&path);
                    warning = Some(match backup {
                        Some(name) => format!(
                            "config.toml повреждён ({error}); сохранён в {name}, загружены настройки по умолчанию"
                        ),
                        None => format!(
                            "config.toml повреждён ({error}); загружены настройки по умолчанию"
                        ),
                    });
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        };
        config.migrate();
        (config, warning)
    }

    /// The effective config: the user's file, the active preset over it, and
    /// the user's own pinned fields over the preset.
    pub fn load() -> Self {
        let mut config = Self::load_user();
        config.apply_theme();
        config
    }

    /// Layer the active preset, then the user's pinned fields, over `self`.
    pub fn apply_theme(&mut self) {
        if let Some(theme) = crate::themes::active() {
            theme.layout.apply_config(self);
        }
        let pinned = self.pinned.clone();
        pinned.apply(self);
    }

    /// Keep older configs in step with layout changes: the vault counter took
    /// the place of the settings button, and settings moved to the far right.
    fn migrate(&mut self) {
        // v1: flat status bar with a combined "vault"/"stats" item.
        let legacy = self
            .status
            .left
            .iter()
            .any(|id| id == "vault" || id == "stats")
            || self
                .modules
                .enabled
                .iter()
                .any(|id| id == "status.vault" || id == "status.stats");
        if legacy {
            self.status = StatusConfig::default();
            self.modules = ModulesConfig::default();
        }

        // v2: upgrade the untouched legacy 9-item toolbar default to include
        // the new formatting/insert tools.
        const LEGACY_TOOLBAR: [&str; 9] = [
            "bold",
            "italic",
            "heading",
            "link",
            "code",
            "quote",
            "list",
            "code_block",
            "rule",
        ];
        if self.toolbar.items.len() == LEGACY_TOOLBAR.len()
            && self
                .toolbar
                .items
                .iter()
                .zip(LEGACY_TOOLBAR)
                .all(|(a, b)| a == b)
        {
            self.toolbar = ToolbarConfig::default();
        }
    }
}

fn write_default(path: &Path) -> std::io::Result<()> {
    let body = toml::to_string_pretty(&Config::default()).map_err(std::io::Error::other)?;
    crate::fsx::write_atomic(path, format!("{TEMPLATE_HEADER}{body}"))
}

fn merge_table(old: &mut toml_edit::Table, new: &toml_edit::Table, prune_missing: bool) {
    let decor = old.decor().clone();
    if prune_missing {
        let missing: Vec<String> = old
            .iter()
            .filter(|(k, _)| !new.contains_key(k))
            .map(|(k, _)| k.to_owned())
            .collect();
        for key in missing {
            old.remove(&key);
        }
    }
    for (key, value) in new.iter() {
        match (old.get_mut(key), value) {
            (Some(toml_edit::Item::Table(old_t)), toml_edit::Item::Table(new_t)) => {
                merge_table(old_t, new_t, prune_missing);
            }
            (Some(toml_edit::Item::Value(old_v)), toml_edit::Item::Value(new_v)) => {
                let v_decor = old_v.decor().clone();
                *old_v = new_v.clone();
                *old_v.decor_mut() = v_decor;
            }
            _ => {
                old.insert(key, value.clone());
            }
        }
    }
    *old.decor_mut() = decor;
}

fn backup_corrupt_config(path: &Path) -> Option<String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = path.with_file_name(format!("config.toml.corrupt-{stamp}"));
    if fs::rename(path, &backup).is_ok() {
        return backup
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_the_flat_status_bar() {
        let mut config = Config::default();
        config.status.left = vec!["vault".to_owned(), "stats".to_owned()];
        config.modules.enabled = vec!["status.vault".to_owned()];

        config.migrate();

        assert_eq!(config.status.left, StatusConfig::default().left);
        assert_eq!(config.modules.enabled, ModulesConfig::default().enabled);
    }

    #[test]
    fn leaves_current_configs_alone() {
        let mut config = Config::default();
        let left = config.status.left.clone();
        config.migrate();
        assert_eq!(config.status.left, left);
    }

    #[test]
    fn migrates_legacy_default_toolbar_and_preserves_custom() {
        let mut config = Config::default();
        config.toolbar.items = [
            "bold",
            "italic",
            "heading",
            "link",
            "code",
            "quote",
            "list",
            "code_block",
            "rule",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        config.migrate();
        assert_eq!(config.toolbar.items, ToolbarConfig::default().items);

        let mut custom = Config::default();
        custom.toolbar.items = vec!["bold".to_owned()];
        custom.migrate();
        assert_eq!(custom.toolbar.items, vec!["bold".to_owned()]);
    }

    #[test]
    fn defaults_roundtrip_through_toml() {
        let text = toml::to_string_pretty(&Config::default()).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(
            parsed.status.left,
            vec!["panel", "divider", "note", "divider", "words"]
        );
        assert_eq!(parsed.status.right.len(), 5);
        assert_eq!(parsed.keymap.toggle_sidebar, "ctrl-e");
    }

    #[test]
    fn sidebar_width_has_a_single_pair_of_bounds() {
        // The drag handle (`MdPad::set_sidebar_width`) and the Settings stepper
        // (`Settings::bump`) both write through `LayoutConfig::set_sidebar_width`,
        // so the same proposed width must land on the same stored value however
        // it was asked for. The old pair of clamps (180..520 for the drag,
        // 160..480 for the stepper) meant dragging to 520 and then pressing "−"
        // jumped to 480.
        let mut layout = LayoutConfig::default();
        for proposed in [0.0, 160.0, 179.0, 180.0, 200.0, 248.0, 400.0, 480.0, 520.0] {
            layout.set_sidebar_width(proposed);
            assert_eq!(
                layout.sidebar_width,
                LayoutConfig::clamp_sidebar_width(proposed),
                "{proposed} must clamp to one value"
            );
            assert_eq!(
                layout.sidebar_width,
                proposed.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
            );
            // Idempotent: re-storing what was clamped cannot move it, which is
            // what makes a drag and a stepper click agree.
            let stored = layout.sidebar_width;
            layout.set_sidebar_width(stored);
            assert_eq!(layout.sidebar_width, stored);
        }
        assert_eq!(layout.sidebar_width, SIDEBAR_MAX_WIDTH);
        layout.set_sidebar_width(-10.0);
        assert_eq!(layout.sidebar_width, SIDEBAR_MIN_WIDTH);

        // The shipped default must already sit inside the bounds, or a fresh
        // config would be re-clamped on the first drag.
        let default = LayoutConfig::default().sidebar_width;
        assert_eq!(
            LayoutConfig::clamp_sidebar_width(default),
            default,
            "the shipped default sidebar width must be inside the bounds"
        );
    }

    #[test]
    fn save_preserves_comments_and_unknown_keys() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mdpad-config-{stamp}"));
        let previous = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", &dir);

        let path = config_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# keep me\n\n[custom]\nkeep = \"yes\"\n").unwrap();

        let mut config = Config::default();
        config.ui.font_size = 15.0;
        config.toolbar.items = vec!["bold".to_owned()];
        config.save().unwrap();

        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("# keep me"));
        assert!(saved.contains("keep = \"yes\""));
        assert!(saved.contains("font_size = 15.0"));
        assert!(saved.contains("items = [\"bold\"]"));

        match previous {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_is_backed_up_with_warning() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mdpad-config-corrupt-{stamp}"));
        let previous = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", &dir);

        let path = config_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not = [valid toml").unwrap();

        let (_config, warning) = Config::load_user_checked();
        assert!(
            warning.is_some(),
            "corrupt config.toml must report a warning"
        );
        let backups: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("config.toml.corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1, "corrupt file must be backed up");

        match previous {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let parsed: Config = toml::from_str(
            r#"
            [status]
            left = ["stats", "panel"]
            "#,
        )
        .unwrap();
        assert_eq!(parsed.status.left, vec!["stats", "panel"]);
        assert_eq!(parsed.status.right.len(), 5);
        assert_eq!(parsed.keymap.save, "ctrl-s");
    }
}
