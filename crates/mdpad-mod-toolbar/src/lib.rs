use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;
use mdpad_core::config::LiveReveal;
use mdpad_core::format::FormatAction;
use mdpad_core::i18n::Lang;
use mdpad_core::icons::Icon;
use mdpad_core::module::{Module, SettingField, SettingKind, Slot};
use mdpad_core::MdPad;

pub struct Toolbar;

fn entry(
    id: &str,
    keymap: &mdpad_core::config::KeyMap,
    lang: Lang,
) -> Option<(FormatAction, Icon, String)> {
    Some(match id {
        "bold" => (
            FormatAction::Bold,
            Icon::Bold,
            format!("{} ({})", lang.t("Жирный", "Bold"), keymap.bold),
        ),
        "italic" => (
            FormatAction::Italic,
            Icon::Italic,
            format!("{} ({})", lang.t("Курсив", "Italic"), keymap.italic),
        ),
        "strikethrough" => (
            FormatAction::Strikethrough,
            Icon::Strikethrough,
            lang.t("Зачёркнутый", "Strikethrough").to_owned(),
        ),
        "highlight" => (
            FormatAction::Highlight,
            Icon::Highlight,
            lang.t("Выделение маркером", "Highlight").to_owned(),
        ),
        "heading" => (
            FormatAction::Heading,
            Icon::Heading,
            lang.t("Заголовок", "Heading").to_owned(),
        ),
        "link" => (
            FormatAction::Link,
            Icon::Link,
            format!("{} ({})", lang.t("Ссылка", "Link"), keymap.link),
        ),
        "wikilink" => (
            FormatAction::Wikilink,
            Icon::Wikilink,
            lang.t("Вики-ссылка [[...]]", "Wikilink [[...]]").to_owned(),
        ),
        "code" => (
            FormatAction::Code,
            Icon::Code,
            lang.t("Код в строке", "Inline code").to_owned(),
        ),
        "quote" => (
            FormatAction::Quote,
            Icon::Quote,
            lang.t("Цитата", "Quote").to_owned(),
        ),
        "callout" => (
            FormatAction::Callout,
            Icon::Callout,
            lang.t("Выноска (> [!NOTE])", "Callout (> [!NOTE])")
                .to_owned(),
        ),
        "list" => (
            FormatAction::List,
            Icon::List,
            lang.t("Список", "List").to_owned(),
        ),
        "task" => (
            FormatAction::TaskList,
            Icon::Task,
            lang.t("Список задач (- [ ])", "Task list (- [ ])")
                .to_owned(),
        ),
        "code_block" => (
            FormatAction::CodeBlock,
            Icon::CodeBlock,
            lang.t("Блок кода", "Code block").to_owned(),
        ),
        "math" => (
            FormatAction::Math,
            Icon::Math,
            lang.t("Формула ($ / $$)", "Math ($ / $$)").to_owned(),
        ),
        "table" => (
            FormatAction::Table,
            Icon::Table,
            lang.t("Таблица GFM", "GFM Table").to_owned(),
        ),
        "rule" => (
            FormatAction::Rule,
            Icon::Rule,
            lang.t("Разделитель", "Horizontal rule").to_owned(),
        ),
        _ => return None,
    })
}

impl Module for Toolbar {
    fn id(&self) -> &'static str {
        "toolbar"
    }

    fn slot(&self) -> Option<Slot> {
        Some(Slot::Toolbar)
    }

    fn settings(&self) -> Vec<SettingField> {
        vec![SettingField {
            key: "icon_size",
            label: "Размер иконок",
            label_en: Some("Icon size"),
            kind: SettingKind::Number {
                default: 16.0,
                min: 12.0,
                max: 24.0,
                step: 1.0,
            },
        }]
    }

    fn render(
        &self,
        _slot: Slot,
        _width: Option<f32>,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let icon_size = app.option_f32("toolbar", "icon_size", 16.0);
        let at_bottom = mdpad_core::layout_spec::toolbar_border_at_bottom(
            &app.config().layout.toolbar_position,
            app.config().layout.toolbar_in_editor,
        );
        let lang = app.lang();
        let config = app.config();
        let height = config.ui.toolbar_height;
        let padding = config.styles.toolbar.padding.unwrap_or(8.0);
        let background =
            mdpad_core::theme::color(&config.styles.toolbar.background, colors.background);
        let border = mdpad_core::theme::color(&config.styles.toolbar.border, colors.border);
        let keymap = config.keymap.clone();
        let items = config.toolbar.items.clone();
        let live_preview = config.editor.live_preview;
        let live_reveal = config.editor.live_reveal;
        let mut children: Vec<AnyElement> = Vec::new();

        for id in items {
            if id == "divider" {
                children.push(
                    div()
                        .w(px(1.))
                        .h(px(16.))
                        .mx(px(4.))
                        .bg(colors.border)
                        .into_any_element(),
                );
                continue;
            }
            let Some((action, icon, tooltip)) = entry(&id, &keymap, lang) else {
                continue;
            };
            children.push(
                Button::new(format!("format-{id}"))
                    .ghost()
                    .small()
                    .tooltip(tooltip)
                    .child(app.icon(icon, icon_size, colors.muted_foreground))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.format(action, window, cx)),
                    )
                    .into_any_element(),
            );
        }

        let live_label = if live_preview { "LIVE" } else { "SRC" };
        let live_color = if live_preview {
            colors.primary
        } else {
            colors.muted_foreground
        };
        let live_tooltip = format!(
            "{} ({})",
            lang.t("Live Preview / Исходный код", "Live Preview / Source Mode",),
            keymap.toggle_live_preview
        );
        let mut controls: Vec<AnyElement> = vec![Button::new("toolbar-live-toggle")
            .ghost()
            .small()
            .tooltip(live_tooltip)
            .child(
                div()
                    .text_xs()
                    .text_color(live_color)
                    .debug_selector(|| "toolbar-live-toggle".to_owned())
                    .child(live_label),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_live_preview(cx);
                this.restore_editor_focus(window, cx);
            }))
            .into_any_element()];

        if live_preview {
            let (reveal_label, next_reveal, reveal_tooltip) = match live_reveal {
                LiveReveal::Span => (
                    "SPAN",
                    LiveReveal::Line,
                    lang.t(
                        "Раскрытие разметки: по фрагменту (нажмите для строки)",
                        "Syntax reveal: per span (click for line)",
                    ),
                ),
                LiveReveal::Line => (
                    "LINE",
                    LiveReveal::Raw,
                    lang.t(
                        "Раскрытие разметки: вся строка (нажмите для исходника)",
                        "Syntax reveal: per line (click for raw)",
                    ),
                ),
                LiveReveal::Raw => (
                    "RAW",
                    LiveReveal::Span,
                    lang.t(
                        "Раскрытие разметки: всегда исходник (нажмите для фрагмента)",
                        "Syntax reveal: always raw (click for span)",
                    ),
                ),
            };
            controls.push(
                Button::new("toolbar-reveal-cycle")
                    .ghost()
                    .small()
                    .tooltip(reveal_tooltip)
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .debug_selector(|| "toolbar-reveal-cycle".to_owned())
                            .child(reveal_label),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_live_reveal(next_reveal, cx);
                        this.restore_editor_focus(window, cx);
                    }))
                    .into_any_element(),
            );
        }

        Some(
            div()
                .h(px(height))
                .min_w(px(0.))
                .overflow_hidden()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .px(px(padding))
                .bg(background)
                // Debug-only tag; the toolbar height is asserted against it.
                .debug_selector(|| "toolbar".into())
                .when(at_bottom, |bar| bar.border_t_1().border_color(border))
                .when(!at_bottom, |bar| bar.border_b_1().border_color(border))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(children),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_1()
                        .pl(px(4.))
                        .children(controls),
                )
                .into_any_element(),
        )
    }
}
