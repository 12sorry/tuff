//! Standalone visual demo window for `tuff-live`.
//!
//! Run with: `cargo run -p tuff-live --example demo`

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use tuff_live::{
    BlockWidgetContext, BlockWidgetProvider, LineKind, LiveEditor, LiveEditorState, LiveTheme,
    RevealPolicy,
};

/// Minimal typographic display-math preview for the standalone demo window.
/// (In `tuff`, real TeX-to-SVG rendering comes from the `mdpad-tex-math` WASM plugin.)
struct DemoMathProvider;

impl BlockWidgetProvider for DemoMathProvider {
    fn handles_math(&self) -> bool {
        true
    }

    fn render_block(
        &self,
        ctx: BlockWidgetContext<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let should_render = match &ctx.line_syntax.kind {
            LineKind::MathSingleLine { .. } => true,
            LineKind::MathFence {
                is_closing,
                closed: true,
                ..
            } => (!ctx.active && !*is_closing) || (ctx.active && *is_closing),
            _ => false,
        };
        if !should_render {
            return None;
        }
        let tex = ctx.block_body?.trim();
        if tex.is_empty() {
            return None;
        }
        let parts = render_tex_parts(tex);
        Some(
            div()
                .w_full()
                .py(px(12.))
                .px(px(16.))
                .my(px(4.))
                .border_1()
                .border_color(rgba(0x75787166))
                .bg(rgba(0x24252366))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(18.))
                .italic()
                .children(parts)
                .into_any_element(),
        )
    }
}

fn render_tex_parts(tex: &str) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let mut rest = tex;
    while let Some(pos) = rest.find(r"\frac{") {
        let before = pretty_tex(&rest[..pos]);
        if !before.is_empty() {
            out.push(div().child(before).into_any_element());
        }
        let after_num_open = &rest[pos + r"\frac{".len()..];
        let Some((num, after_num)) = take_brace_group(after_num_open) else {
            out.push(div().child(pretty_tex(&rest[pos..])).into_any_element());
            return out;
        };
        let Some(after_den_open) = after_num.strip_prefix('{') else {
            out.push(div().child(pretty_tex(&rest[pos..])).into_any_element());
            return out;
        };
        let Some((den, tail)) = take_brace_group(after_den_open) else {
            out.push(div().child(pretty_tex(&rest[pos..])).into_any_element());
            return out;
        };
        out.push(
            div()
                .flex()
                .flex_col()
                .items_center()
                .px(px(2.))
                .child(div().text_size(px(15.)).child(pretty_tex(num)))
                .child(div().w_full().h(px(1.)).bg(rgba(0xc9cbc4cc)))
                .child(div().text_size(px(15.)).child(pretty_tex(den)))
                .into_any_element(),
        );
        rest = tail;
    }
    let tail = pretty_tex(rest);
    if !tail.is_empty() {
        out.push(div().child(tail).into_any_element());
    }
    out
}

fn take_brace_group(s: &str) -> Option<(&str, &str)> {
    let mut depth = 1usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[..idx], &s[idx + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

fn pretty_tex(s: &str) -> String {
    let replaced = s
        .replace(r"\int", "∫")
        .replace(r"\sum", "∑")
        .replace(r"\prod", "∏")
        .replace(r"\infty", "∞")
        .replace(r"\pi", "π")
        .replace(r"\alpha", "α")
        .replace(r"\beta", "β")
        .replace(r"\gamma", "γ")
        .replace(r"\pm", "±")
        .replace(r"\times", "×")
        .replace(r"\cdot", "·")
        .replace(r"\le", "≤")
        .replace(r"\ge", "≥")
        .replace(r"\ne", "≠")
        .replace(r"\approx", "≈")
        .replace(r"\to", "→")
        .replace(r"\,", " ");

    let mut out = String::with_capacity(replaced.len());
    let mut chars = replaced.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '^' {
            if let Some(next) = chars.peek().copied() {
                if let Some(sup) = to_superscript(next) {
                    out.push(sup);
                    chars.next();
                    continue;
                }
            }
        } else if ch == '_' {
            if let Some(next) = chars.peek().copied() {
                if let Some(sub) = to_subscript(next) {
                    out.push(sub);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

fn to_superscript(c: char) -> Option<char> {
    Some(match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        'n' => 'ⁿ',
        'x' => 'ˣ',
        _ => return None,
    })
}

fn to_subscript(c: char) -> Option<char> {
    Some(match c {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        _ => return None,
    })
}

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

> [!TIP] СОВЕТ
> Нажми `Ctrl+Click` по ссылке или кликни по ячейке таблицы, чтобы отредактировать её.

> [!WARNING]
> Блок предупреждения без кастомного заголовка берёт дефолтный.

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
        let mut theme = match (self.dark, self.mono_headings) {
            (true, false) => LiveTheme::tuff_dark(),
            (false, false) => LiveTheme::tuff_light(),
            (true, true) => LiveTheme::tuff_mono_dark(),
            (false, true) => LiveTheme::tuff_mono_light(),
        };
        theme.callout_labels = tuff_live::CalloutKind::default_title_ru;
        theme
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
                let mut theme = LiveTheme::tuff_dark();
                theme.callout_labels = tuff_live::CalloutKind::default_title_ru;
                state.set_theme(theme, cx);
                state.set_widget_provider(Some(Arc::new(DemoMathProvider)), cx);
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
