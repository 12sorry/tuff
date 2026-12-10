use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use mdpad_core::app::VimMode;
use mdpad_core::i18n::Lang;
use mdpad_core::icons::Icon;
use mdpad_core::module::{Module, SettingField, SettingKind};
use mdpad_core::store::ViewMode;
use mdpad_core::theme::Tokens;
use mdpad_core::MdPad;

/// Sidebar toggle.
pub struct Panel;

impl Module for Panel {
    fn id(&self) -> &'static str {
        "status.panel"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["panel"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let key = app.config().keymap.toggle_sidebar.clone();
        let lang = app.lang();
        let color = Theme::global(cx).colors.muted_foreground;
        Some(
            Button::new("status-sidebar")
                .ghost()
                .small()
                .when(app.sidebar_open(), |button| button.secondary())
                .tooltip(match lang {
                    Lang::Ru => format!("Панель заметок ({key})"),
                    Lang::En => format!("Notes panel ({key})"),
                })
                .compact()
                .child(app.icon(Icon::Panel, app.config().ui.status_icon_size(), color))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                .into_any_element(),
        )
    }
}

/// Number of folders in the vault.
pub struct Folders;

impl Module for Folders {
    fn id(&self) -> &'static str {
        "status.folders"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["folders"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let vault = app.vault()?;
        let unit = match app.lang() {
            Lang::Ru => plural(vault.folders, ["папка", "папки", "папок"]),
            Lang::En => plural_en(vault.folders, "folder", "folders"),
        };
        Some(
            div()
                .text_size(px(app.config().ui.small()))
                .child(format!("{} {unit}", vault.folders))
                .into_any_element(),
        )
    }
}

/// Number of notes in the vault.
pub struct Notes;

impl Module for Notes {
    fn id(&self) -> &'static str {
        "status.notes"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["notes"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let vault = app.vault()?;
        let unit = match app.lang() {
            Lang::Ru => plural(vault.notes, ["заметка", "заметки", "заметок"]),
            Lang::En => plural_en(vault.notes, "note", "notes"),
        };
        Some(
            div()
                .text_size(px(app.config().ui.small()))
                .child(format!("{} {unit}", vault.notes))
                .into_any_element(),
        )
    }
}

/// Word counter.
pub struct Words;

impl Module for Words {
    fn id(&self) -> &'static str {
        "status.words"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["words"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let words = app.document_stats().words;
        let unit = match app.lang() {
            Lang::Ru => plural(words, ["слово", "слова", "слов"]),
            Lang::En => plural_en(words, "word", "words"),
        };
        Some(
            div()
                .text_size(px(app.config().ui.small()))
                .child(format!("{} {unit}", group_digits(words)))
                .into_any_element(),
        )
    }
}

/// Character counter.
pub struct Chars;

impl Module for Chars {
    fn id(&self) -> &'static str {
        "status.chars"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["chars"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let chars = app.document_stats().chars;
        let label = match app.lang() {
            Lang::Ru => format!("{} симв.", group_digits(chars)),
            Lang::En => format!(
                "{} {}",
                group_digits(chars),
                plural_en(chars, "char", "chars")
            ),
        };
        Some(
            div()
                .text_size(px(app.config().ui.small()))
                .child(label)
                .into_any_element(),
        )
    }
}

/// Line counter.
pub struct Lines;

impl Module for Lines {
    fn id(&self) -> &'static str {
        "status.lines"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["lines"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        _cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let lines = app.document_stats().lines;
        let unit = match app.lang() {
            Lang::Ru => plural(lines, ["строка", "строки", "строк"]),
            Lang::En => plural_en(lines, "line", "lines"),
        };
        Some(
            div()
                .text_size(px(app.config().ui.small()))
                .child(format!("{lines} {unit}"))
                .into_any_element(),
        )
    }
}

/// Vertical separator between status bar sections.
pub struct Divider;

impl Module for Divider {
    fn id(&self) -> &'static str {
        "status.divider"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["divider"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        _app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        Some(
            div()
                .w(px(1.))
                .h(px(_app.config().ui.status_icon_size().max(14.)))
                .bg(colors.border)
                .into_any_element(),
        )
    }
}

/// Settings window opener.
pub struct SettingsButton;

impl Module for SettingsButton {
    fn id(&self) -> &'static str {
        "status.settings"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["settings"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let color = Theme::global(cx).colors.muted_foreground;
        Some(
            Button::new("status-settings")
                .ghost()
                .small()
                .tooltip(app.lang().t("Настройки", "Settings"))
                .compact()
                .child(app.icon(Icon::Settings, app.config().ui.status_icon_size(), color))
                .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx)))
                .into_any_element(),
        )
    }
}

/// Saved / modified indicator.
pub struct StateItem;

impl Module for StateItem {
    fn id(&self) -> &'static str {
        "status.state"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["state"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let small = app.config().ui.small();
        let dirty = app.is_dirty();
        if app.vim_enabled() {
            let mut label = app.vim_mode_label().to_owned();
            if let Some(pending) = app.vim_pending() {
                label.push(' ');
                if pending == ' ' {
                    label.push_str("<space>");
                } else {
                    label.push(pending);
                }
            }
            if dirty {
                label.push_str(" •");
            }
            let warn = Tokens::get(cx).warn;
            let color = match app.vim_mode() {
                VimMode::Normal => colors.muted_foreground,
                VimMode::Insert => colors.success.opacity(0.75),
                VimMode::Replace => warn.opacity(0.78),
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock => warn.opacity(0.75),
                VimMode::Command => colors.primary.opacity(0.8),
            };
            return Some(
                div()
                    .text_size(px(small))
                    .font_family(app.config().ui.mono_font_family.clone())
                    .text_color(color)
                    .child(label)
                    .into_any_element(),
            );
        }
        let lang = app.lang();
        Some(
            div()
                .text_size(px(small))
                .text_color(if dirty {
                    colors.primary
                } else {
                    colors.muted_foreground
                })
                .child(if dirty {
                    lang.t("Есть изменения", "Modified")
                } else if app.has_path() {
                    lang.t("Сохранено", "Saved")
                } else {
                    lang.t("Черновик", "Draft")
                })
                .into_any_element(),
        )
    }
}

/// Current note name with a dirty dot.
pub struct NoteItem;

impl Module for NoteItem {
    fn id(&self) -> &'static str {
        "status.note"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["note"]
    }

    fn settings(&self) -> Vec<SettingField> {
        vec![SettingField {
            key: "mono",
            label: "Моноширинное имя",
            label_en: Some("Monospace name"),
            kind: SettingKind::Toggle { default: true },
        }]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let small = app.config().ui.small();
        let dirty = app.is_dirty();
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                // A long note name is the only item on the left that may give
                // way: `min_w_0` lets the row shrink below its text width,
                // `truncate` turns the overflow into an ellipsis instead of
                // pushing the right-hand group (modes, settings) out of the
                // window. See `MdPad::render_status`, which owns the split
                // between the two groups.
                .min_w_0()
                .flex_shrink(1.0)
                .child({
                    let mut name = div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(small))
                        .text_color(colors.foreground)
                        .child(app.name().to_owned());
                    if app.option_bool("status.note", "mono", true) {
                        name = name.font_family(app.config().ui.mono_font_family.clone());
                    }
                    name
                })
                .when(dirty, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .size(px(5.))
                            .rounded(px(3.))
                            .bg(colors.primary),
                    )
                })
                .into_any_element(),
        )
    }
}

/// Edit / split / preview switcher.
pub struct ModesItem;

impl Module for ModesItem {
    fn id(&self) -> &'static str {
        "status.modes"
    }

    fn status_items(&self) -> &'static [&'static str] {
        &["modes"]
    }

    fn status_item(
        &self,
        _id: &str,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let current = app.mode();
        let lang = app.lang();
        let colors = Theme::global(cx).colors;
        let glyph_icons = app.config().ui.glyph_icons;
        let small = app.config().ui.small();
        let mono_family = app.config().ui.mono_font_family.clone();
        let mode_button = |app: &MdPad,
                           cx: &mut Context<MdPad>,
                           id: &'static str,
                           mode: ViewMode,
                           icon: Icon,
                           short: &'static str,
                           label: &'static str| {
            let active = current == mode;
            let color = if active {
                colors.primary_foreground
            } else {
                colors.muted_foreground
            };
            let content = if glyph_icons {
                div()
                    .px(px(5.))
                    .text_size(px((small - 0.5).max(9.)))
                    .font_family(mono_family.clone())
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(color)
                    .debug_selector(move || format!("glyph-{}", icon.name()))
                    .child(short)
                    .into_any_element()
            } else {
                app.icon(icon, app.config().ui.status_icon_size(), color)
            };
            Button::new(id)
                .small()
                .compact()
                .tooltip(label)
                .when(active, |button| button.primary())
                .child(content)
                .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                // Debug-only tag, so the headless tests can place the glyphs
                // they expect inside this row without guessing coordinates.
                .debug_selector(|| "status-modes".into())
                .child(mode_button(
                    app,
                    cx,
                    "mode-edit",
                    ViewMode::Edit,
                    Icon::Edit,
                    "EDIT",
                    lang.t("Правка", "Edit"),
                ))
                .child(mode_button(
                    app,
                    cx,
                    "mode-split",
                    ViewMode::Split,
                    Icon::Split,
                    "SPLIT",
                    lang.t("Сплит", "Split"),
                ))
                .child(mode_button(
                    app,
                    cx,
                    "mode-preview",
                    ViewMode::Preview,
                    Icon::Preview,
                    "READ",
                    lang.t("Чтение", "Read"),
                ))
                .into_any_element(),
        )
    }
}

fn group_digits(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(ch);
    }
    out
}

fn plural(count: usize, forms: [&'static str; 3]) -> &'static str {
    let mod100 = count % 100;
    let mod10 = count % 10;
    if (11..=14).contains(&mod100) {
        return forms[2];
    }
    if mod10 == 1 {
        return forms[0];
    }
    if (2..=4).contains(&mod10) {
        return forms[1];
    }
    forms[2]
}

fn plural_en(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 {
        one
    } else {
        many
    }
}
