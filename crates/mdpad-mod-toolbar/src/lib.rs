use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;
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
        "list" => (
            FormatAction::List,
            Icon::List,
            lang.t("Список", "List").to_owned(),
        ),
        "code_block" => (
            FormatAction::CodeBlock,
            Icon::CodeBlock,
            lang.t("Блок кода", "Code block").to_owned(),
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

        Some(
            div()
                .h(px(height))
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
                .children(children)
                .into_any_element(),
        )
    }
}
