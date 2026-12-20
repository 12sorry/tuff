//! Standalone visual demo window for `tuff-live`.
//!
//! Run with: `cargo run -p tuff-live --example demo`

use gpui_kit::prelude::*;
use gpui_kit::*;
use tuff_live::{LiveEditor, LiveEditorState, LiveTheme, RevealPolicy};

const SAMPLE: &str = r#"# tuff-live — Obsidian-style Live Preview

Обычный абзац с **жирным**, *курсивом*, ***жирным курсивом***, ~~зачёркнутым~~, `inline code` и ==подсветкой==.
Также работает [ссылка с балансом скобок](https://en.wikipedia.org/wiki/Rust_(programming_language)) и [[WikiLink|Алиас]], плюс экранирование \*звезды\*.

## Списки и задачи

### Подзаголовок 3 уровня

- Первый пункт
- Второй пункт
  - Вложенный пункт
- [ ] Сделать live-preview
- [x] Вынести в отдельный крейт `tuff-live`

> Цитата с **форматированием** внутри
> > И второй уровень вложенности

- > Цитата внутри списка

---

```rust
fn main() {
    println!("Привет из tuff-live!");
}
```

## Таблица и математика

| Фича | Режим | Статус |
| :--- | :---: | ---: |
| Bold / Italic / Code | `PerSpan` | Готово |
| Wikilinks `[[a\|b]]` | `PerLine` | Готово |
| Формулы $E = mc^2$ | `AlwaysRaw` | Готово |

$$
\int_0^1 x^2\,dx = \frac{1}{3}
$$

Незакрытая ссылка [broken](https://example.com остаётся видимой, а строка ниже не ломается:
[ref]: https://example.com
"#;

struct DemoApp {
    editor: Entity<LiveEditorState>,
    dark: bool,
    mono_headings: bool,
}

impl DemoApp {
    fn current_theme(&self) -> LiveTheme {
        match (self.dark, self.mono_headings) {
            (true, false) => LiveTheme::tuff_dark(),
            (false, false) => LiveTheme::tuff_light(),
            (true, true) => LiveTheme::tuff_mono_dark(),
            (false, true) => LiveTheme::tuff_mono_light(),
        }
    }
}

impl Render for DemoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let policy = self.editor.read(cx).reveal_policy();
        let theme = self.editor.read(cx).theme().clone();
        let border = theme.hr;
        let bg = theme.background;
        let fg = theme.foreground;
        let accent = theme.accent;

        let policy_btn = |label: &'static str, target: RevealPolicy, cx: &mut Context<Self>| {
            let active = policy == target;
            div()
                .id(label)
                .px(px(8.))
                .py(px(3.))
                .border_1()
                .border_color(if active { accent } else { border })
                .bg(if active { accent } else { bg })
                .text_color(if active { bg } else { fg })
                .text_size(px(12.))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor.update(cx, |s, cx| {
                        s.set_reveal_policy(target, cx);
                    });
                }))
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .font_family(theme.font_family.clone())
            .child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(policy_btn("PerSpan", RevealPolicy::PerSpan, cx))
                            .child(policy_btn("PerLine", RevealPolicy::PerLine, cx))
                            .child(policy_btn("AlwaysRaw", RevealPolicy::AlwaysRaw, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("mono-toggle")
                                    .px(px(8.))
                                    .py(px(3.))
                                    .border_1()
                                    .border_color(if self.mono_headings { accent } else { border })
                                    .bg(if self.mono_headings { accent } else { bg })
                                    .text_color(if self.mono_headings { bg } else { fg })
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .child(if self.mono_headings {
                                        "Headings: Mono"
                                    } else {
                                        "Headings: Scaled"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.mono_headings = !this.mono_headings;
                                        let next = this.current_theme();
                                        this.editor.update(cx, |s, cx| {
                                            s.set_theme(next, cx);
                                        });
                                    })),
                            )
                            .child(
                                div()
                                    .id("theme-toggle")
                                    .px(px(8.))
                                    .py(px(3.))
                                    .border_1()
                                    .border_color(border)
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .child(if self.dark {
                                        "Theme: Dark"
                                    } else {
                                        "Theme: Light"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dark = !this.dark;
                                        let next = this.current_theme();
                                        this.editor.update(cx, |s, cx| {
                                            s.set_theme(next, cx);
                                        });
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(LiveEditor::new(self.editor.clone())),
            )
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(960.), px(720.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let editor = cx.new(|cx| {
                let mut state = LiveEditorState::new(SAMPLE, cx);
                // Place initial caret on the first body paragraph so headings render cleanly on launch.
                if let Some(pos) = SAMPLE.find("Обычный абзац") {
                    state.set_selected_range(pos..pos, cx);
                }
                state.focus(window, cx);
                state
            });
            cx.new(|_| DemoApp {
                editor,
                dark: true,
                mono_headings: false,
            })
        })
        .expect("open demo window");
    });
}
