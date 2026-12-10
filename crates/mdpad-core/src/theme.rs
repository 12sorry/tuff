use std::fs;
use std::path::PathBuf;

use gpui_kit::component::theme::{ThemeColor, ThemeTokens};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use serde::Deserialize;

use crate::config::UiConfig;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeKind {
    #[default]
    Light,
    Dark,
}

impl ThemeKind {
    pub fn is_dark(self) -> bool {
        matches!(self, ThemeKind::Dark)
    }
}

/// Colour overrides loaded from `~/.config/mdpad/theme.toml`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ThemeOverrides {
    pub light: PaletteOverride,
    pub dark: PaletteOverride,
    /// Optional surface colours; explicit `[styles.*]` in config wins.
    pub styles: crate::config::Styles,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct PaletteOverride {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub border: Option<String>,
    pub muted: Option<String>,
    pub muted_foreground: Option<String>,
    pub primary: Option<String>,
    pub primary_foreground: Option<String>,
    pub primary_hover: Option<String>,
    pub secondary: Option<String>,
    pub accent: Option<String>,
    /// Selection background; `Tokens::select_bg` mirrors it.
    pub selection: Option<String>,
    pub caret: Option<String>,
    /// Selection text. Falls back to `foreground`.
    pub select_fg: Option<String>,
    /// Error / danger text. Falls back to the engine's `danger`.
    pub error: Option<String>,
    /// Warning text. Falls back to the engine's `warning`.
    pub warn: Option<String>,
    /// Link text. Falls back to the engine's `link`.
    pub link: Option<String>,
    /// Code block and inline code surface. Falls back to `muted`.
    pub code_bg: Option<String>,
    /// Blockquote bar. Falls back to `border`.
    pub quote_bar: Option<String>,
    /// Horizontal rule. Falls back to `border`.
    pub hr: Option<String>,
    /// Table header surface. Falls back to the engine's `table_head`.
    pub table_head: Option<String>,
    /// Secondary caption text (sidebar hints, subtitles). Falls back to a
    /// high-contrast blend of `foreground` and `muted_foreground`, so an old
    /// theme keeps working while small text is legible in both modes.
    pub secondary_fg: Option<String>,
}

/// Colour roles a theme can set that the engine palette does not name.
///
/// `theme.toml` may omit every one of them: [`Tokens::from_palette`] derives a
/// value from the palette that is already resolved, which is exactly what the
/// UI painted before these tokens existed, so an old theme file looks the
/// same. Registered as a GPUI global by [`apply`] so modules can read it the
/// way they read `Theme::colors`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    /// Selection background; the same colour as `ThemeColor::selection`.
    pub select_bg: Hsla,
    pub select_fg: Hsla,
    pub error: Hsla,
    pub warn: Hsla,
    pub link: Hsla,
    pub code_bg: Hsla,
    pub quote_bar: Hsla,
    pub hr: Hsla,
    pub table_head: Hsla,
    /// Text for secondary captions: closer to `foreground` than
    /// `muted_foreground` so 11px hints stay readable. The palette override
    /// `secondary_fg` can set it explicitly.
    pub secondary_fg: Hsla,
}

impl gpui::Global for Tokens {}

impl Tokens {
    /// Fallbacks, derived from the palette the engine already resolved.
    ///
    /// Each one is the colour the UI read before the token existed:
    /// selection text was `foreground` on the `selection` tint, code blocks
    /// used `muted`, quotes and rules used `border`, and error/warn/link/
    /// table head were the engine defaults the app never overrode.
    pub fn from_palette(colors: &ThemeColor) -> Self {
        Self {
            select_bg: colors.selection,
            select_fg: colors.foreground,
            error: colors.danger,
            warn: colors.warning,
            link: colors.link,
            code_bg: colors.muted,
            quote_bar: colors.border,
            hr: colors.border,
            table_head: colors.table_head,
            // 80% foreground keeps small hints well above the contrast floor;
            // 20% muted leaves them visually secondary rather than primary.
            secondary_fg: colors
                .foreground
                .blend(colors.muted_foreground.opacity(0.2)),
        }
    }

    /// Fallbacks with whatever the theme file set on top of them.
    pub fn resolve(colors: &ThemeColor, palette: &PaletteOverride) -> Self {
        let base = Self::from_palette(colors);
        Self {
            select_fg: pick(&palette.select_fg, base.select_fg),
            error: pick(&palette.error, base.error),
            warn: pick(&palette.warn, base.warn),
            link: pick(&palette.link, base.link),
            code_bg: pick(&palette.code_bg, base.code_bg),
            quote_bar: pick(&palette.quote_bar, base.quote_bar),
            hr: pick(&palette.hr, base.hr),
            table_head: pick(&palette.table_head, base.table_head),
            secondary_fg: pick(&palette.secondary_fg, base.secondary_fg),
            ..base
        }
    }

    /// Tokens of the active theme.
    ///
    /// The global is missing only before [`apply`] has run (a bare
    /// `TestAppContext`) or in a process that never themed a window; the
    /// fallbacks keep rendering sane instead of panicking.
    pub fn get(cx: &App) -> Self {
        match cx.try_global::<Tokens>() {
            Some(tokens) => *tokens,
            None => Self::from_palette(&Theme::global(cx).colors),
        }
    }
}

pub fn overrides_path() -> PathBuf {
    crate::config::config_dir().join("theme.toml")
}

/// Palette used by the HUD preset; separate from the user's `theme.toml`.
pub fn hud_overrides_path() -> PathBuf {
    crate::config::config_dir().join("theme.hud.toml")
}

const TEMPLATE: &str = "\
# mdpad — тема. Файл читается при запуске; цвета в формате #rrggbb.
# Секции [light] и [dark] независимы, любой ключ можно опустить.
#
# Необязательные роли (значение по умолчанию — в скобках; если ключ не
# задан, старые темы выглядят как раньше):
#   select_fg  — текст выделения            (foreground)
#   error      — ошибки                     (движок: danger)
#   warn       — предупреждения             (движок: warning)
#   link       — ссылки                     (движок: link)
#   code_bg    — блок и inline-код          (muted)
#   quote_bar  — полоса цитаты              (border)
#   hr         — горизонтальная линия       (border)
#   table_head — шапка таблицы              (движок: table_head)

[light]
background = \"#f7f6f3\"
foreground = \"#1c1a17\"
border = \"#e3dfd7\"
muted = \"#eeece6\"
muted_foreground = \"#6f6a62\"
primary = \"#b0502a\"
primary_foreground = \"#fffdf8\"
primary_hover = \"#c05c33\"
secondary = \"#efece5\"
accent = \"#f0e6df\"
selection = \"#f0d9c9\"
caret = \"#b0502a\"

[dark]
background = \"#141413\"
foreground = \"#f2efe9\"
border = \"#2c2b28\"
muted = \"#24231f\"
muted_foreground = \"#9a948b\"
primary = \"#e08a5c\"
primary_foreground = \"#1a1a18\"
primary_hover = \"#e89a72\"
secondary = \"#22221f\"
accent = \"#2a2723\"
selection = \"#4a3527\"
caret = \"#e08a5c\"
";

pub fn load_overrides() -> ThemeOverrides {
    if let Some(theme) = crate::themes::active() {
        if theme.has_colors {
            if let Ok(raw) = fs::read_to_string(theme.colors_path()) {
                if let Ok(overrides) = toml::from_str(&raw) {
                    return overrides;
                }
            }
        }
        return ThemeOverrides::default();
    }
    let mut path = overrides_path();
    match crate::preset::active() {
        crate::preset::Preset::Hud => {
            let hud = hud_overrides_path();
            if hud.exists() {
                path = hud;
            }
        }
        crate::preset::Preset::Tuff => {
            let tuff = crate::preset::tuff_theme_path();
            if !tuff.exists() {
                let _ = crate::fsx::write_atomic(&tuff, crate::preset::TUFF_COLORS);
            }
            if tuff.exists() {
                path = tuff;
            }
        }
        _ => {}
    }
    if !path.exists() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = crate::fsx::write_atomic(&path, TEMPLATE);
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| toml::from_str(&raw).ok())
        .unwrap_or_default()
}

fn parse_hex(text: &str) -> Option<Hsla> {
    let value = text.trim().trim_start_matches('#');
    let channel = |range: std::ops::Range<usize>| u32::from_str_radix(value.get(range)?, 16).ok();
    let (red, green, blue, alpha) = match value.len() {
        6 => (channel(0..2)?, channel(2..4)?, channel(4..6)?, 255),
        8 => (
            channel(0..2)?,
            channel(2..4)?,
            channel(4..6)?,
            channel(6..8)?,
        ),
        _ => return None,
    };
    Some(rgba((red << 24) | (green << 16) | (blue << 8) | alpha).into())
}

/// Colour from a `#rrggbb` string, or `fallback` when unset/invalid.
pub fn color(override_value: &Option<String>, fallback: Hsla) -> Hsla {
    pick(override_value, fallback)
}

fn pick(override_value: &Option<String>, fallback: Hsla) -> Hsla {
    override_value
        .as_deref()
        .and_then(parse_hex)
        .unwrap_or(fallback)
}

/// Apply the twelve base palette fields to an engine palette.
///
/// Pure so the theme file's resolution can be tested without a window: the
/// tokens in [`Tokens::resolve`] are derived *after* this runs, which is what
/// makes `code_bg` follow the theme's own `muted` rather than the engine's.
pub fn apply_palette(colors: &mut ThemeColor, palette: &PaletteOverride, dark: bool) {
    if dark {
        colors.background = pick(&palette.background, rgb(0x141413).into());
        colors.foreground = pick(&palette.foreground, rgb(0xf2efe9).into());
        colors.border = pick(&palette.border, rgb(0x2c2b28).into());
        colors.muted = pick(&palette.muted, rgb(0x24231f).into());
        colors.muted_foreground = pick(&palette.muted_foreground, rgb(0x9a948b).into());
        colors.primary = pick(&palette.primary, rgb(0xe08a5c).into());
        colors.primary_foreground = pick(&palette.primary_foreground, rgb(0x1a1a18).into());
        colors.primary_hover = pick(&palette.primary_hover, rgb(0xe89a72).into());
        colors.secondary = pick(&palette.secondary, rgb(0x22221f).into());
        colors.secondary_foreground = rgb(0xf2efe9).into();
        colors.accent = pick(&palette.accent, rgb(0x2a2723).into());
        colors.selection = pick(&palette.selection, rgb(0x4a3527).into());
        colors.caret = pick(&palette.caret, rgb(0xe08a5c).into());
    } else {
        colors.background = pick(&palette.background, rgb(0xf7f6f3).into());
        colors.foreground = pick(&palette.foreground, rgb(0x1c1a17).into());
        colors.border = pick(&palette.border, rgb(0xe3dfd7).into());
        colors.muted = pick(&palette.muted, rgb(0xeeece6).into());
        colors.muted_foreground = pick(&palette.muted_foreground, rgb(0x6f6a62).into());
        colors.primary = pick(&palette.primary, rgb(0xb0502a).into());
        colors.primary_foreground = pick(&palette.primary_foreground, rgb(0xfffdf8).into());
        colors.primary_hover = pick(&palette.primary_hover, rgb(0xc05c33).into());
        colors.secondary = pick(&palette.secondary, rgb(0xefece5).into());
        colors.secondary_foreground = rgb(0x1c1a17).into();
        colors.accent = pick(&palette.accent, rgb(0xf0e6df).into());
        colors.selection = pick(&palette.selection, rgb(0xf0d9c9).into());
        colors.caret = pick(&palette.caret, rgb(0xb0502a).into());
    }
}

pub fn apply(cx: &mut App, kind: ThemeKind, ui: &UiConfig, overrides: &ThemeOverrides) {
    let mode = if kind.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);

    let dark = kind.is_dark();
    // Resolved inside `Theme::update` (which hands out `&mut Theme` only) and
    // installed as a global right after: the tokens are not fields of the
    // engine's `ThemeColor`, but every module reads them like one.
    let mut tokens = Tokens::from_palette(&ThemeColor::light());
    Theme::update(cx, |theme| {
        theme.font_family = ui.font_family.clone().into();
        theme.mono_font_family = ui.mono_font_family.clone().into();
        theme.font_size = px(ui.font_size);
        theme.mono_font_size = px(ui.mono_font_size);
        theme.radius = px(ui.radius);
        theme.radius_lg = px(ui.radius + 3.0);

        let palette = if dark {
            &overrides.dark
        } else {
            &overrides.light
        };
        apply_palette(&mut theme.colors, palette, dark);

        let primary = theme.colors.primary;
        let primary_hover = theme.colors.primary_hover;
        let primary_foreground = theme.colors.primary_foreground;
        // After the twelve base fields, so `code_bg` falls back to the theme's
        // own `muted` and `quote_bar`/`hr` to its own `border`. The three
        // roles the engine does have a field for are then written back into
        // `ThemeColor`, which is what widgets and the text view read.
        tokens = Tokens::resolve(&theme.colors, palette);
        theme.colors.link = tokens.link;
        theme.colors.danger = tokens.error;
        theme.colors.warning = tokens.warn;
        theme.colors.table_head = tokens.table_head;
        theme.tokens = ThemeTokens::from(theme.colors);
        theme.tokens.button_primary = primary.into();
        theme.tokens.button_primary_hover = primary_hover.into();
        theme.tokens.button_primary_active = primary.into();
        theme.tokens.button_primary_foreground = primary_foreground.into();
        // Hover of a default (non-outline) button used the engine's
        // `button_hover`, which is the muted surface; the palette's `accent`
        // is the documented hover background for list rows and buttons, and
        // unlike `muted` a theme can set it to a real surface.
        theme.tokens.button_hover = theme.colors.accent.into();
    });
    cx.set_global(tokens);
}
