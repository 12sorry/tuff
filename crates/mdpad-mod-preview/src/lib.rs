#![recursion_limit = "512"]

use gpui_kit::base::text::{markdown_ast, MarkdownNode, MarkdownParseContext, MarkdownPlugin};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::theme::Theme;
use gpui_kit::rems;
use gpui_kit::*;

use std::path::PathBuf;
use std::sync::Arc;

use mdpad_core::config::{Config, PreviewConfig};
use mdpad_core::images;
use mdpad_core::module::{MarkdownEnhancer, Module, Slot};
use mdpad_core::theme::Tokens;
use mdpad_core::MdPad;

pub struct Preview;

/// Heading size relative to the body text.
///
/// `scale` is the ratio of H1 to the body text, and every deeper level halves
/// the extra size it adds above the body:
///
/// ```text
/// size(level) = body * (1 + (scale - 1) * 2^(1 - level))
/// size(1)     = body * scale
/// ```
///
/// So `1.0` puts every level exactly at the body size (a marked, mono heading
/// look), `1.5` gives H1 = 1.5 × body and H2 = 1.25 × body, and `2.0` gives
/// 2 / 1.5 / 1.25 / 1.125 — a ladder in which no level shrinks below the body.
/// A scale below `1.0` would make a heading smaller than the text it heads, so
/// it is raised to `1.0` rather than silently producing a different number.
fn heading_size(level: u8, body: f32, scale: f32) -> f32 {
    let level = level.clamp(1, 6) as i32;
    let step = 2f32.powi(1 - level);
    body * (1.0 + (scale.max(1.0) - 1.0) * step)
}

/// The engine's own heading steps (gpui-base `node::heading_metrics`), mirrored
/// for the frames where the preview draws a heading itself (`heading_marks` or
/// `heading_rules`): switching one of those on must change the marks and the
/// rules, not the sizes of the headings that `heading_scale` did not touch.
fn default_heading_ratio(level: u8) -> f32 {
    match level {
        1 => 1.8,
        2 => 4. / 3.,
        3 => 17. / 15.,
        4 => 1.0,
        5 => 14. / 15.,
        _ => 13. / 15.,
    }
}

/// Reading-mode typography for one frame, resolved from `[preview]`.
///
/// The toggles default to off, which is exactly the rendering the preview had
/// before they existed; `heading_scale` defaults to unset, which keeps the
/// engine's built-in scale.
#[derive(Clone, Debug, PartialEq)]
struct Typography {
    /// Body font size in logical pixels.
    body: f32,
    heading_scale: Option<f32>,
    heading_marks: bool,
    heading_rules: bool,
    mono_task_markers: bool,
    mono_code_blocks: bool,
    mono_inline_code: bool,
}

impl Typography {
    fn from_config(preview: &PreviewConfig, body: f32) -> Self {
        Self {
            body,
            heading_scale: preview.heading_scale,
            heading_marks: preview.heading_marks.unwrap_or(false),
            heading_rules: preview.heading_rules.unwrap_or(false),
            mono_task_markers: preview.mono_task_markers.unwrap_or(false),
            mono_code_blocks: preview.mono_code_blocks.unwrap_or(false),
            mono_inline_code: preview.mono_inline_code.unwrap_or(false),
        }
    }

    /// Size of a heading at `level`; the engine's steps when no scale is set.
    fn heading_size(&self, level: u8) -> f32 {
        match self.heading_scale {
            Some(scale) => heading_size(level, self.body, scale),
            None => self.body * default_heading_ratio(level),
        }
    }
}

/// A heading the preview draws itself.
///
/// The engine's heading block has no hook for a `#` prefix, and its rules are
/// painted in the shared border colour, so `heading_marks` / `heading_rules`
/// turn headings into a plugin node: the mark, the rule and the text size then
/// live in the element tree this crate owns.
#[derive(Clone)]
struct HeadingData {
    level: u8,
    /// The heading text without its Markdown `#`s.
    content: String,
    /// Byte offset of the heading in the document; keys the nested view.
    offset: usize,
}

/// What the heading renderer needs from the frame it was built in.
#[derive(Clone)]
struct HeadingStyle {
    typography: Typography,
    text_style: TextViewStyle,
    font_family: String,
    mono_family: String,
    /// Mark colour: the `fg_dim` role, `muted_foreground`.
    mark: Hsla,
    /// Rule colour: the `hr` token.
    rule: Hsla,
    line_height: Option<f32>,
}

fn heading_element(data: &HeadingData, style: &HeadingStyle) -> AnyElement {
    let size = style.typography.heading_size(data.level);
    let mut block = div().w_full().min_w_0().pt(px(size * 0.4));
    if style.typography.heading_rules && data.level <= 2 {
        block = block
            .pb(px(size * 0.18))
            .border_b_1()
            .border_color(style.rule)
            .debug_selector(|| "preview-heading-rule".to_owned());
    }
    let mut row = div().flex().flex_row().items_start().w_full().min_w_0();
    if style.typography.heading_marks {
        // The mark shares the text's line box, so the two runs start on the
        // same baseline instead of the mark floating above the title.
        let mark_line_height = style.line_height.unwrap_or(size * 1.618);
        row = row
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "preview-heading-mark".to_owned())
                    .font_family(style.mono_family.clone())
                    .text_size(px(size))
                    .line_height(px(mark_line_height))
                    .text_color(style.mark)
                    .child("#".repeat(data.level.clamp(1, 6) as usize)),
            )
            .child(div().flex_none().w(px(size * 0.35)));
    }
    let mut text = TextView::markdown(
        ElementId::NamedInteger("mdpad-heading-text".into(), data.offset as u64),
        data.content.clone(),
    )
    .style(style.text_style.clone())
    .text_size(px(size))
    .font_family(style.font_family.clone())
    .font_weight(FontWeight::SEMIBOLD)
    .w_full()
    .selectable(true);
    if let Some(line_height) = style.line_height {
        text = text.line_height(px(line_height));
    }
    // `TextView` has no `debug_selector`, so the box that proves the heading
    // did not collapse is its flex cell.
    let cell = div()
        .flex_1()
        .min_w_0()
        .debug_selector(|| "preview-heading-text".to_owned())
        .child(text);
    block.child(row.child(cell)).into_any_element()
}

/// Block renderer for the headings [`HeadingData`] replaced.
fn heading_renderer(
    style: HeadingStyle,
) -> impl Fn(&MarkdownNode, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static {
    move |node, _, _| {
        node.data::<HeadingData>()
            .map(|data| heading_element(data, &style))
            .unwrap_or_else(|| div().into_any_element())
    }
}

/// Heading text from its Markdown source: at most `depth` `#` marks and the
/// space after them are the mark, not the title. A setext heading keeps its
/// level in an underline instead, so that line goes too.
fn heading_content(source: &str, depth: u8) -> String {
    let trimmed = source.trim();
    let text = match trimmed.rsplit_once('\n') {
        Some((head, underline)) if is_setext_underline(underline) => head.trim_end(),
        _ => trimmed,
    };
    let mut s = text.trim_start();
    for _ in 0..depth {
        if let Some(rest) = s.strip_prefix('#') {
            s = rest;
        } else {
            break;
        }
    }
    s.trim().to_owned()
}

/// `===` / `---` under a setext heading.
fn is_setext_underline(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty()
        && (line.bytes().all(|byte| byte == b'=') || line.bytes().all(|byte| byte == b'-'))
}

/// Font the reading pane draws its body text in. The Document tab edits
/// `ui.mono_font_family`, so that is the default; an explicit
/// `[preview] font_family` still wins (Tuff pins JetBrains Mono this way).
///
/// This is applied to both the wrapper `div` and the `TextView` element.
/// gpui-base 0.9's `TextViewStyle` has no base font-family field; the family
/// the markdown body runs use comes from the element text style, which the
/// wrapper sets and the view pins again.
fn preview_font_family(preview: &PreviewConfig, mono_font_family: &str) -> String {
    preview
        .font_family
        .clone()
        .unwrap_or_else(|| mono_font_family.to_owned())
}

/// `TextViewStyle` for the reading pane: token colours, the heading formula and
/// the mono toggles. Pure, so the style can be asserted without a window.
fn preview_text_style(
    typography: &Typography,
    tokens: &Tokens,
    mono_family: &str,
    paragraph_gap: Option<f32>,
) -> TextViewStyle {
    let mut code_block = StyleRefinement::default().bg(tokens.code_bg);
    if typography.mono_code_blocks {
        code_block.text.font_family = Some(mono_family.to_owned().into());
    }
    // Fenced blocks and inline code paint `code_bg`. The engine derives both
    // from `muted`, which is also a UI surface, so a theme could not recolour
    // code without recolouring every muted panel.
    let mut style = TextViewStyle::default()
        .code_block(code_block)
        .inline_code(HighlightStyle {
            background_color: Some(tokens.code_bg),
            ..Default::default()
        });
    if let Some(gap) = paragraph_gap {
        style = style.paragraph_gap(rems(gap.clamp(0.0, 4.0)));
    }
    if let Some(scale) = typography.heading_scale {
        // The engine resolves heading sizes against `heading_base_font_size`,
        // not against the view's own text size, and defaults it to 14 px; left
        // there, `heading_scale = 1.0` would still be 26.6 px. It is set only
        // when a scale is given, so an unset scale keeps the engine's path
        // (and therefore today's sizes) untouched.
        style.heading_base_font_size = px(typography.body);
        style = style
            .heading_font_size(move |level, base| px(heading_size(level, base.as_f32(), scale)));
    }
    style
}

/// Inline-code refinement: the mono family when the toggle is on, and nothing
/// at all when it is off, so the engine's own choice stays in force.
fn inline_code_refinement(typography: &Typography, mono_family: &str) -> StyleRefinement {
    if typography.mono_inline_code {
        StyleRefinement::default().font_family(mono_family.to_owned())
    } else {
        StyleRefinement::default()
    }
}

#[derive(Clone, Copy)]
struct CheckboxColors {
    accent: Hsla,
    foreground: Hsla,
    border: Hsla,
    surface: Hsla,
    muted: Hsla,
    /// The `fg` role: a mono task marker's text.
    text: Hsla,
}

/// One rendered list, with task items and ordinary items side by side.
#[derive(Clone)]
struct TaskListData {
    ordered: bool,
    start: u32,
    items: Vec<TaskItemData>,
}

#[derive(Clone)]
struct TaskItemData {
    /// `None` for an ordinary bullet/numbered item.
    checked: Option<bool>,
    /// Byte offset of the `[` in the original document.
    offset: Option<usize>,
    /// Stable key for the nested `TextView` states.
    key: usize,
    blocks: Vec<TaskBlock>,
}

#[derive(Clone)]
enum TaskBlock {
    Markdown(String),
    List(TaskListData),
}

/// Replaces task lists with a layout where the checkbox takes the place of
/// the bullet. The built-in `TextView` list renderer draws both a bullet and
/// a checkbox for `- [ ]` items, which pushes the checkbox out of the list's
/// text column; rendering the whole list ourselves keeps one marker per row.
#[derive(Clone)]
struct TaskListPlugin {
    entity: WeakEntity<MdPad>,
    colors: CheckboxColors,
    /// `quote_bar` for a nested text view inside a task item.
    quote_bar: Hsla,
    /// `hr` token, for rules drawn as plugin nodes.
    rule: Hsla,
    /// Body font size in logical pixels.
    size: f32,
    check_size: f32,
    radius: f32,
    font_family: String,
    /// The configured mono family: task markers, and optional code.
    mono_family: String,
    line_height: Option<f32>,
    /// Paragraph gap in pixels; the rule keeps the engine's spacing.
    paragraph_gap: f32,
    typography: Typography,
    text_style: TextViewStyle,
    image_base: Option<PathBuf>,
    vault_root: Option<PathBuf>,
    enhancers: Vec<Arc<dyn MarkdownEnhancer>>,
    config: Config,
    available_width: f32,
    offset_map: Arc<OffsetMap>,
}

impl TaskListPlugin {
    fn heading_style(&self) -> HeadingStyle {
        HeadingStyle {
            typography: self.typography.clone(),
            text_style: self.text_style.clone(),
            font_family: self.font_family.clone(),
            mono_family: self.mono_family.clone(),
            mark: self.colors.muted,
            rule: self.rule,
            line_height: self.line_height,
        }
    }

    fn checkbox(&self, checked: bool, offset: usize) -> AnyElement {
        let colors = self.colors;
        let entity = self.entity.clone();
        let size = self.check_size;
        let on_click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = entity.update(cx, |mdpad, cx| {
                mdpad.toggle_task_checkbox(offset, window, cx)
            });
        };
        if self.typography.mono_task_markers {
            // The same marker the source uses, in the mono font: no box and no
            // tick glyph, which a mono font may not even have.
            return div()
                .id(ElementId::NamedInteger("mdpad-task".into(), offset as u64))
                .flex()
                .flex_none()
                .justify_end()
                .debug_selector(|| "preview-task-mono".to_owned())
                .font_family(self.mono_family.clone())
                .text_color(colors.text)
                .cursor_pointer()
                .hover(|style| style.opacity(0.82))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(on_click)
                .child(if checked { "[x]" } else { "[ ]" })
                .into_any_element();
        }
        div()
            .id(ElementId::NamedInteger("mdpad-task".into(), offset as u64))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(size))
            .h(px(size))
            .rounded(px(self.radius))
            .border_1()
            .border_color(if checked {
                colors.accent
            } else {
                colors.border
            })
            .bg(if checked {
                colors.accent
            } else {
                colors.surface
            })
            .cursor_pointer()
            .hover(|style| {
                if checked {
                    style.opacity(0.82)
                } else {
                    style.border_color(colors.accent)
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(on_click)
            .children(if checked {
                Some(
                    div()
                        .text_size(px(size * 0.82))
                        .line_height(px(size))
                        .text_color(colors.foreground)
                        .child("✓"),
                )
            } else {
                None
            })
            .into_any_element()
    }

    /// The block renderers a task-item body needs: the same heading and rule
    /// nodes the top-level view registers, so a heading or a `---` inside a
    /// task item is not left as its own source text.
    fn with_block_renderers(&self, view: TextView) -> TextView {
        let rule = self.rule;
        let gap = self.paragraph_gap;
        let size = self.size;
        view.markdown_block_renderer("mdpad-heading", heading_renderer(self.heading_style()))
            .markdown_block_renderer("mdpad-rule", move |_, _, _| rule_element(rule, size, gap))
    }

    fn body_block(&self, markdown: &str, item_key: usize, block_ix: usize) -> AnyElement {
        let id = format!("mdpad-task-block-{item_key}-{block_ix}");
        let mut view = TextView::markdown(
            ElementId::NamedInteger(id.into(), item_key as u64),
            markdown.to_owned(),
        )
        .style(self.text_style.clone())
        .text_size(px(self.size))
        .font_family(self.font_family.clone())
        .w_full()
        .selectable(true)
        .inline_code_style(inline_code_refinement(&self.typography, &self.mono_family));
        if let Some(line_height) = self.line_height {
            view = view.line_height(px(line_height));
        }
        for enhancer in &self.enhancers {
            view = enhancer.apply(view, &self.config, self.available_width);
        }
        let view = view
            .image_source({
                let base = self.image_base.clone();
                let vault = self.vault_root.clone();
                move |uri| {
                    images::image_source_in_vault(
                        &uri.to_string(),
                        base.as_deref(),
                        vault.as_deref(),
                    )
                }
            })
            .blockquote_style(StyleRefinement::default().border_color(self.quote_bar));
        self.with_block_renderers(view)
            .plugin(self.clone())
            .into_any_element()
    }

    fn render_list(&self, data: &TaskListData) -> AnyElement {
        // `[x]` is three glyphs wide, so the mono marker needs a wider column
        // than a bullet: at 14 px that is ~25 px against a 19.6 px column.
        let indent = if self.typography.mono_task_markers {
            self.size * 2.2
        } else {
            self.size * 1.4
        };
        // TextView's default line height is the golden ratio; keep the marker
        // centered on the first line of the item, not on the top of the row.
        let line_height = self.line_height.unwrap_or(self.size * 1.618);
        let mut list = div().flex().flex_col().w_full().min_w_0();
        for (ix, item) in data.items.iter().enumerate() {
            let marker = if let Some(checked) = item.checked {
                self.checkbox(checked, item.offset.unwrap_or_default())
            } else {
                let label = if data.ordered {
                    format!("{}.", data.start + ix as u32)
                } else {
                    "•".to_owned()
                };
                div()
                    .text_color(self.colors.muted)
                    .child(label)
                    .into_any_element()
            };

            let mut body = div().flex_auto().min_w_0().flex().flex_col();
            for (block_ix, block) in item.blocks.iter().enumerate() {
                body = match block {
                    TaskBlock::Markdown(markdown) => {
                        body.child(self.body_block(markdown, item.key, block_ix))
                    }
                    TaskBlock::List(nested) => body.child(
                        div()
                            .pl(px(indent))
                            .pt(px(self.size * 0.15))
                            .child(self.render_list(nested)),
                    ),
                };
            }

            let mut row = div()
                .flex()
                .items_start()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .w(px(indent))
                        .h(px(line_height))
                        .pr(px(indent * 0.3))
                        .child(marker),
                )
                .child(body);
            if ix > 0 {
                row = row.pt(px(self.size * 0.3));
            }
            list = list.child(row);
        }
        list.into_any_element()
    }
}

impl MarkdownPlugin for TaskListPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "mdpad-task-list"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        if matches!(node, markdown_ast::Node::ThematicBreak(_)) {
            // The engine draws a rule as `div().bg(style.border())`, and that
            // border colour is shared with code blocks and tables, so `hr`
            // could never be a token of its own. Parsing the node here puts
            // it in the element tree, where `rule_element` paints it in `hr`.
            //
            // `text`/`markdown` keep the source so copying the document still
            // yields the `---` the user wrote.
            return Some(
                MarkdownNode::new("mdpad-rule", ())
                    .text("---")
                    .markdown("---"),
            );
        }
        if let markdown_ast::Node::Heading(heading) = node {
            // Only when the preview owns headings: with both options off the
            // engine renders them, exactly as it did before they existed.
            if !self.typography.heading_marks && !self.typography.heading_rules {
                return None;
            }
            let source = cx.node_source(node).unwrap_or_default();
            let offset = node
                .position()
                .map(|position| cx.offset() + position.start.offset)
                .unwrap_or_default();
            return Some(
                MarkdownNode::new(
                    "mdpad-heading",
                    HeadingData {
                        level: heading.depth,
                        content: heading_content(source, heading.depth),
                        offset,
                    },
                )
                .text(source.trim_end().to_owned())
                .markdown(source.to_owned()),
            );
        }
        let source = cx.node_source(node).unwrap_or_default().to_owned();
        let source_offset = parse_task_list(node, cx, true, &self.offset_map);
        source_offset.map(|data| {
            MarkdownNode::new("mdpad-task-list", data)
                .text(source.clone())
                .markdown(source)
        })
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        node.data::<TaskListData>()
            .map(|data| self.render_list(data))
            .unwrap_or_else(|| div().into_any_element())
    }
}

/// One Markdown horizontal rule, in the `hr` token.
///
/// Spacing repeats the engine's: 1.6 × the body size around the hairline,
/// minus the paragraph gap the block above already left. Registered as a
/// block renderer by name — a `MarkdownPlugin` can only register a renderer
/// under its own name, and this node is parsed by the task-list plugin.
fn rule_element(hr: Hsla, size: f32, gap: f32) -> AnyElement {
    let space = size * 1.6;
    div()
        .w_full()
        .pt(px((space - gap).max(0.0)))
        .pb(px(space))
        .child(
            div()
                .debug_selector(|| "preview-rule".to_owned())
                .w_full()
                .h(px(1.0))
                .bg(hr),
        )
        .into_any_element()
}

fn parse_task_list(
    node: &markdown_ast::Node,
    cx: &MarkdownParseContext<'_>,
    require_task: bool,
    offset_map: &OffsetMap,
) -> Option<TaskListData> {
    let markdown_ast::Node::List(list) = node else {
        return None;
    };
    if require_task && !list.children.iter().any(contains_task) {
        return None;
    }
    let mut items = Vec::new();
    for (ix, child) in list.children.iter().enumerate() {
        let markdown_ast::Node::ListItem(item) = child else {
            continue;
        };
        let position = child.position();
        let source = position
            .and_then(|_| cx.node_source(child))
            .unwrap_or_default();
        let checked = item.checked;
        let offset = checked.and_then(|_| {
            position
                .and_then(|position| checkbox_offset(source, cx.offset() + position.start.offset))
                .map(|rewritten| offset_map.to_original(rewritten))
        });
        let key = position
            .map(|position| cx.offset() + position.start.offset)
            .unwrap_or(ix);
        let mut blocks = Vec::new();
        for sub in &item.children {
            match sub {
                markdown_ast::Node::List(_) => {
                    if let Some(nested) = parse_task_list(sub, cx, false, offset_map) {
                        blocks.push(TaskBlock::List(nested));
                    }
                }
                _ => {
                    if let Some(source) = cx.node_source(sub) {
                        blocks.push(TaskBlock::Markdown(dedent_block(source)));
                    }
                }
            }
        }
        items.push(TaskItemData {
            checked,
            offset,
            key,
            blocks,
        });
    }
    if items.is_empty() {
        return None;
    }
    Some(TaskListData {
        ordered: list.ordered,
        start: list.start.unwrap_or(1),
        items,
    })
}

/// Whether a task item appears anywhere below this node.
fn contains_task(node: &markdown_ast::Node) -> bool {
    match node {
        markdown_ast::Node::List(list) => list.children.iter().any(contains_task),
        markdown_ast::Node::ListItem(item) => {
            item.checked.is_some() || item.children.iter().any(contains_task)
        }
        _ => false,
    }
}

/// Remove the block's own indentation from every line it was taken out of
/// its list item with. Without this, a fenced block nested under a task can
/// end up with an indented closing fence, which Markdown then treats as code
/// content and shows literally.
fn dedent_block(source: &str) -> String {
    let indent = source
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.chars().take_while(|ch| *ch == ' ').count())
        .unwrap_or(0);
    let mut out = String::with_capacity(source.len());
    for (index, line) in source.lines().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let cut = line
            .chars()
            .take(indent)
            .take_while(|ch| *ch == ' ')
            .count();
        out.push_str(&line[cut..]);
    }
    out
}

/// Absolute byte offset of the checkbox's `[` inside one list item.
fn checkbox_offset(source: &str, base: usize) -> Option<usize> {
    let first = source.split('\n').next()?;
    let bytes = first.as_bytes();
    let mut index = 0;
    while index + 2 < bytes.len() {
        if bytes[index] == b'[' && bytes[index + 2] == b']' {
            match bytes[index + 1] {
                b' ' | b'x' | b'X' => return Some(base + index),
                _ => {}
            }
        }
        index += 1;
    }
    None
}

impl Module for Preview {
    fn id(&self) -> &'static str {
        "preview"
    }

    fn slot(&self) -> Option<Slot> {
        Some(Slot::Preview)
    }

    fn render(
        &self,
        _slot: Slot,
        width: Option<f32>,
        _window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let colors = Theme::global(cx).colors;
        let ui = app.config().ui.clone();
        let config = app.config();
        let background =
            mdpad_core::theme::color(&config.styles.preview.background, colors.background);
        let padding_source = config
            .styles
            .preview
            .padding
            .unwrap_or(config.layout.editor_padding);
        let max_width = app.config().layout.preview_max_width.clamp(240., 1600.);
        let align = config.layout.content_align.as_str();
        // Same geometry as the editor: the column is laid out from the slot
        // width, `preview_max_width` caps it unless the mode is `full`, and the
        // padding is inset once per side.
        let column = width.map(|width| {
            mdpad_core::layout_spec::ContentColumn::new(width, align, padding_source, max_width)
        });
        // Same rule as the editor's insets: a pane narrower than 2 × padding
        // must not lay its box out at the padding minimum and paint outside
        // the slot that handed it the width.
        let padding = column.as_ref().map_or(padding_source, |c| c.padding);
        let preview_family = preview_font_family(&config.preview, &ui.mono_font_family);
        // The Document tab edits mono_font_size / mono_font_family, not the
        // interface font. Read mode follows that document font unless
        // [preview] explicitly overrides it.
        let preview_size = config.preview.font_size.unwrap_or(ui.mono());
        let tokens = Tokens::get(cx);
        let typography = Typography::from_config(&config.preview, preview_size);
        let mono_family = ui.mono_font_family.clone();
        let text_style = preview_text_style(
            &typography,
            &tokens,
            &mono_family,
            config.preview.paragraph_gap,
        );
        let paragraph_gap = config.preview.paragraph_gap.unwrap_or(0.75).clamp(0.0, 4.0);
        let rule_gap = preview_size * paragraph_gap;
        let rule_hr = tokens.hr;
        let vault_root = app.vault().map(|vault| vault.root.clone());
        let image_base =
            images::resolve_base(&config.images, app.current_path(), vault_root.as_deref());
        let (mut source, offset_map) = cached_wikilink_images(app.content(), app.content_stamp());
        if let Some((query, current)) = app.find_query(cx) {
            let match_hex = rgba_hex(tokens.warn, 0.30);
            let current_hex = rgba_hex(colors.primary, 0.55);
            source = SharedString::from(highlight_markdown_matches(
                &source,
                &query,
                current,
                &match_hex,
                &current_hex,
            ));
        }
        let enhancers = app.markdown_enhancers().to_vec();
        // Width the Markdown content actually gets, not the raw pane width:
        // enhancers (math SVG) must fit inside the text column, which `full`
        // stretches to the padded pane.
        let available_width = column
            .as_ref()
            .map_or_else(|| max_width, |c| c.width)
            .max(160.0);
        let plugin = TaskListPlugin {
            entity: cx.entity().downgrade(),
            colors: CheckboxColors {
                accent: colors.primary,
                foreground: colors.primary_foreground,
                border: colors.muted_foreground,
                surface: background,
                muted: colors.muted_foreground,
                text: colors.foreground,
            },
            quote_bar: tokens.quote_bar,
            rule: tokens.hr,
            size: preview_size,
            check_size: (preview_size * 0.92).round().clamp(11.0, 22.0),
            radius: ui.radius.clamp(0.0, 4.0),
            font_family: preview_family.clone(),
            mono_family: mono_family.clone(),
            line_height: config
                .preview
                .line_height
                .map(|value| preview_size * value.clamp(0.8, 2.5)),
            paragraph_gap: rule_gap,
            typography: typography.clone(),
            text_style: text_style.clone(),
            image_base: image_base.clone(),
            vault_root: vault_root.clone(),
            enhancers: enhancers.clone(),
            config: config.clone(),
            available_width,
            offset_map,
        };
        let preview_scroll = app.preview_scroll().clone();
        let mut pane = div().relative().h_full().id("preview");
        pane = pane.debug_selector(|| "preview-pane".to_owned());
        pane = match width {
            // Same rule as the editor: a width is the intended size, not a
            // licence to paint outside the slot that handed it out.
            Some(width) => pane.w(px(width)).min_w(px(0.0)).flex_shrink(1.0),
            None => pane.flex_grow(1.0).flex_basis(px(0.0)).min_w(px(0.0)),
        };
        Some(
            pane.on_drop::<ExternalPaths>(cx.listener(
                |this, paths: &ExternalPaths, window, cx| {
                    this.drop_image_paths(paths.paths(), window, cx);
                },
            ))
            .bg(background)
            .child(
                div()
                    .id("preview-scroll")
                    .w_full()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&preview_scroll)
                    .child({
                        let mut body = div()
                            .text_size(px(preview_size))
                            .font_family(preview_family.clone())
                            .debug_selector(|| "preview-column".to_owned());
                        body = match column.as_ref() {
                            Some(column) => body.w(px(column.width)),
                            None => body.w_full(),
                        };
                        if let Some(line_height) = config.preview.line_height {
                            body = body.line_height(px(preview_size * line_height.clamp(0.8, 2.5)));
                        }
                        let mut content = div().w_full().px(px(padding)).py(px(padding)).flex();
                        if column.as_ref().is_some_and(|column| column.centered) {
                            content = content.justify_center();
                        }
                        content.child({
                            let mut view = TextView::markdown("mdpad.preview", source)
                                .style(text_style.clone())
                                // Belt-and-braces: the wrapper div above already
                                // supplies this family to the markdown runs (verified
                                // on a real display), but pinning it on the view too
                                // keeps it even if an enhancer replaces the wrapper.
                                .font_family(preview_family.clone())
                                .selectable(true)
                                .scrollable(false)
                                .blockquote_style(
                                    StyleRefinement::default().border_color(tokens.quote_bar),
                                )
                                .inline_code_style(inline_code_refinement(
                                    &typography,
                                    &mono_family,
                                ))
                                .image_source({
                                    let base = image_base.clone();
                                    let vault = vault_root.clone();
                                    move |uri| {
                                        images::image_source_in_vault(
                                            &uri.to_string(),
                                            base.as_deref(),
                                            vault.as_deref(),
                                        )
                                    }
                                });
                            for enhancer in &enhancers {
                                view = enhancer.apply(view, config, available_width);
                            }
                            // `plugin` parses the rule and the headings; their
                            // renderers have to be registered under the nodes' own
                            // names, because a plugin registers only one renderer, for
                            // its own name.
                            body.child(
                                view.plugin(plugin.clone())
                                    .markdown_block_renderer("mdpad-rule", move |_, _, _| {
                                        rule_element(rule_hr, preview_size, rule_gap)
                                    })
                                    .markdown_block_renderer(
                                        "mdpad-heading",
                                        heading_renderer(plugin.heading_style()),
                                    ),
                            )
                        })
                    }),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(14.))
                    .child(
                        gpui_kit::base::Scrollbar::vertical(&preview_scroll).viewport_from_layout(),
                    ),
            )
            .into_any_element(),
        )
    }
}

/// Maps byte offsets in the rewritten preview text back to byte offsets in
/// the original editor document so clicking a checkbox after `![[...]]` embeds
/// toggles the right `[ ]` in the source.
#[derive(Default)]
struct OffsetMap {
    /// Sorted `(rewritten_end, orig_end)` anchors at the end of each rewrite.
    anchors: Vec<(usize, usize)>,
}

impl OffsetMap {
    fn to_original(&self, rewritten_offset: usize) -> usize {
        let ix = self
            .anchors
            .partition_point(|(rewritten_end, _)| *rewritten_end <= rewritten_offset);
        if ix == 0 {
            rewritten_offset
        } else {
            let (rewritten_end, orig_end) = self.anchors[ix - 1];
            orig_end + (rewritten_offset - rewritten_end)
        }
    }
}

/// Rewritten Obsidian embeds for the current text, cached by `(instance_id, generation)`.
///
/// The preview asks for this on every frame (cursor moves, hover), while the
/// document changes far less often. Handing out a [`SharedString`] keeps the
/// hand-off to `TextView::markdown` cheap: cloning it is a refcount bump.
fn cached_wikilink_images(source: &str, stamp: (u64, u64)) -> (SharedString, Arc<OffsetMap>) {
    static CACHE: std::sync::Mutex<Option<((u64, u64), SharedString, Arc<OffsetMap>)>> =
        std::sync::Mutex::new(None);
    if let Ok(guard) = CACHE.lock() {
        if let Some((cached_stamp, text, map)) = guard.as_ref() {
            if *cached_stamp == stamp {
                return (text.clone(), map.clone());
            }
        }
    }
    let (rewritten, map) = wikilink_images_mapped(source);
    let shared = SharedString::from(rewritten);
    let map = Arc::new(map);
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((stamp, shared.clone(), map.clone()));
    }
    (shared, map)
}

/// Rewrite Obsidian image embeds (`![[photo.png]]`) into standard Markdown
/// images. Non-image embeds are left untouched; fenced code is skipped.
#[cfg_attr(not(test), allow(dead_code))]
fn wikilink_images(source: &str) -> String {
    wikilink_images_mapped(source).0
}

fn wikilink_images_mapped(source: &str) -> (String, OffsetMap) {
    let mut out = String::with_capacity(source.len());
    let mut anchors = Vec::new();
    let mut orig_pos = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut svg_buf: Option<String> = None;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if svg_buf.is_none() {
            if let Some(marker) = fence_marker(trimmed) {
                match fence {
                    None => fence = Some(marker),
                    Some((open, length)) if open == marker.0 && marker.1 >= length => fence = None,
                    Some(_) => {}
                }
            }
        }
        if fence.is_none() {
            if let Some(buf) = svg_buf.as_mut() {
                buf.push_str(line);
                if line.contains("</svg>") {
                    let finished = svg_buf.take().unwrap_or_default();
                    let svg_clean = ensure_svg_xmlns(finished.trim());
                    let encoded = base64_encode(svg_clean.as_bytes());
                    out.push_str(&format!("\n![svg](data:image/svg+xml;base64,{encoded})\n"));
                    anchors.push((out.len(), orig_pos + line.len()));
                }
                orig_pos += line.len();
                continue;
            }
            if trimmed.starts_with("<svg")
                && trimmed
                    .as_bytes()
                    .get(4)
                    .is_some_and(|b| matches!(b, b' ' | b'>' | b'\t' | b'\r' | b'\n'))
            {
                if line.contains("</svg>") {
                    let svg_clean = ensure_svg_xmlns(trimmed.trim());
                    let encoded = base64_encode(svg_clean.as_bytes());
                    out.push_str(&format!("![svg](data:image/svg+xml;base64,{encoded})\n"));
                    anchors.push((out.len(), orig_pos + line.len()));
                } else {
                    svg_buf = Some(line.to_owned());
                }
                orig_pos += line.len();
                continue;
            }
            if line.contains("![[") {
                rewrite_embeds(line, orig_pos, &mut out, &mut anchors);
                orig_pos += line.len();
                continue;
            }
        }
        out.push_str(line);
        orig_pos += line.len();
    }
    if let Some(unclosed) = svg_buf {
        out.push_str(&unclosed);
    }
    (out, OffsetMap { anchors })
}

fn ensure_svg_xmlns(svg: &str) -> String {
    if svg.contains("xmlns=") {
        svg.to_owned()
    } else if let Some(rest) = svg.strip_prefix("<svg") {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\"{rest}")
    } else {
        svg.to_owned()
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn rewrite_embeds(
    line: &str,
    line_orig_start: usize,
    out: &mut String,
    anchors: &mut Vec<(usize, usize)>,
) {
    let mut rest = line;
    let mut consumed = 0usize;
    while let Some(start) = rest.find("![[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = after.find("]]") else {
            out.push_str(&rest[start..]);
            return;
        };
        let inner = &after[..end];
        let (target, alt) = inner.split_once('|').unwrap_or((inner, inner));
        let target = target.split('#').next().unwrap_or(target).trim();
        let alt = alt.trim();
        let orig_token_len = 3 + end + 2;
        if is_image_target(target) {
            let alt = if alt.is_empty() || alt == target {
                PathBuf::from(target)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| target.to_owned())
            } else {
                alt.to_owned()
            };
            let destination = if target.contains(' ') {
                format!("<{target}>")
            } else {
                target.to_owned()
            };
            out.push_str(&format!("![{alt}]({destination})"));
            let orig_end = line_orig_start + consumed + start + orig_token_len;
            anchors.push((out.len(), orig_end));
        } else {
            out.push_str(&rest[start..start + orig_token_len]);
        }
        consumed += start + orig_token_len;
        rest = &after[end + 2..];
    }
    out.push_str(rest);
}

fn is_image_target(target: &str) -> bool {
    let extension = PathBuf::from(target)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    matches!(
        extension.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tif" | "tiff" | "ico")
    )
}

fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next()?;
    if !matches!(ch, '`' | '~') {
        return None;
    }
    let length = trimmed.chars().take_while(|value| *value == ch).count();
    (length >= 3).then_some((ch, length))
}

fn rgba_hex(color: Hsla, alpha: f32) -> String {
    let rgba = color.to_rgb();
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

/// Wrap case-insensitive matches of `query` in `<mark color="...">` for READ
/// mode, skipping fenced code blocks, inline code, HTML tags and link URLs.
fn highlight_markdown_matches(
    source: &str,
    query: &str,
    current: usize,
    match_hex: &str,
    current_hex: &str,
) -> String {
    if query.is_empty() {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len() + 64);
    let mut fence: Option<(char, usize)> = None;
    let mut match_index = 0usize;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(marker) = fence_marker(trimmed) {
            match fence {
                None => fence = Some(marker),
                Some((open, length)) if open == marker.0 && marker.1 >= length => fence = None,
                Some(_) => {}
            }
            out.push_str(line);
            continue;
        }
        if fence.is_some() {
            out.push_str(line);
            continue;
        }
        highlight_line_outside_code(
            line,
            query,
            &mut match_index,
            current,
            match_hex,
            current_hex,
            &mut out,
        );
    }
    out
}

fn highlight_line_outside_code(
    line: &str,
    query: &str,
    match_index: &mut usize,
    current: usize,
    match_hex: &str,
    current_hex: &str,
    out: &mut String,
) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |segment: &str, match_index: &mut usize, out: &mut String| {
        if segment.is_empty() {
            return;
        }
        let ranges = mdpad_core::app::find_case_insensitive_ranges(segment, query);
        if ranges.is_empty() {
            out.push_str(segment);
            return;
        }
        let mut cursor = 0usize;
        for (start, end) in ranges {
            out.push_str(&segment[cursor..start]);
            let color = if *match_index == current {
                current_hex
            } else {
                match_hex
            };
            *match_index += 1;
            out.push_str(&format!(
                "<mark color=\"{color}\">{}</mark>",
                &segment[start..end]
            ));
            cursor = end;
        }
        out.push_str(&segment[cursor..]);
    };

    while i < bytes.len() {
        if bytes[i] == b'`' {
            flush_plain(&line[plain_start..i], match_index, out);
            let tick_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let tick_len = i - tick_start;
            let rest = &line[i..];
            if let Some(close_rel) = rest.find(&"`".repeat(tick_len)) {
                let end = i + close_rel + tick_len;
                out.push_str(&line[tick_start..end]);
                i = end;
                plain_start = i;
                continue;
            } else {
                out.push_str(&line[tick_start..]);
                return;
            }
        }
        if bytes[i] == b']' && bytes.get(i + 1) == Some(&b'(') {
            flush_plain(&line[plain_start..i + 2], match_index, out);
            i += 2;
            let mut depth = 1usize;
            let url_start = i;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'(' {
                    depth += 1;
                } else if bytes[i] == b')' {
                    depth -= 1;
                }
                i += 1;
            }
            out.push_str(&line[url_start..i]);
            plain_start = i;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some(close_rel) = line[i + 1..].find('>') {
                flush_plain(&line[plain_start..i], match_index, out);
                let end = i + 1 + close_rel + 1;
                out.push_str(&line[i..end]);
                i = end;
                plain_start = i;
                continue;
            }
        }
        let ch_len = line[i..].chars().next().map(char::len_utf8).unwrap_or(1);
        i += ch_len;
    }
    flush_plain(&line[plain_start..], match_index, out);
}

#[cfg(test)]
mod tests {
    use super::{checkbox_offset, dedent_block, wikilink_images};

    #[test]
    fn obsidian_embeds_become_markdown_images() {
        assert_eq!(wikilink_images("![[photo.png]]\n"), "![photo](photo.png)\n");
        assert_eq!(
            wikilink_images("![[pics/a b.jpg|Кошка]]\n"),
            "![Кошка](<pics/a b.jpg>)\n"
        );
        assert_eq!(wikilink_images("![[note]]\n"), "![[note]]\n");
    }

    #[test]
    fn embeds_inside_code_are_left_alone() {
        let source = "```\n![[photo.png]]\n```\n![[photo.png]]\n";
        assert_eq!(
            wikilink_images(source),
            "```\n![[photo.png]]\n```\n![photo](photo.png)\n"
        );
    }

    #[test]
    fn checkbox_offset_points_at_the_marker() {
        let source = "  - [x] done\n";
        assert_eq!(checkbox_offset(source, 100), Some(104));
        assert_eq!(source.as_bytes()[4], b'[');
    }

    #[test]
    fn dedent_removes_the_list_item_indent() {
        assert_eq!(
            dedent_block("    ```rust\n      let x = 1;\n      ```"),
            "```rust\n  let x = 1;\n  ```"
        );
        assert_eq!(dedent_block("text\n   more"), "text\n   more");
    }

    #[test]
    fn offset_map_maps_checkbox_after_obsidian_embeds() {
        let original = "![[photo.png]]\n\n![[pics/a b.jpg|Кошка]]\n\n- [ ] task\n";
        let (rewritten, map) = super::wikilink_images_mapped(original);
        let rewritten_idx = rewritten.find("[ ]").expect("checkbox in rewritten");
        let mapped_idx = map.to_original(rewritten_idx);
        assert_eq!(&original[mapped_idx..mapped_idx + 3], "[ ]");
    }

    #[test]
    fn highlight_markdown_matches_skips_code_and_urls() {
        let src = "Hello `hello` [hello](https://hello.test)\n```\nhello\n```\nHello again\n";
        let out = super::highlight_markdown_matches(src, "hello", 1, "#11111144", "#22222288");
        assert!(out.contains("<mark color=\"#11111144\">Hello</mark> `hello` [<mark color=\"#22222288\">hello</mark>](https://hello.test)"));
        assert!(out.contains("```\nhello\n```"));
        assert!(out.contains("<mark color=\"#11111144\">Hello</mark> again"));
    }

    #[test]
    fn checkbox_offset_needs_a_task_marker() {
        assert_eq!(checkbox_offset("- [y] nope\n", 0), None);
        assert_eq!(checkbox_offset("- [ ]\n", 0), Some(2));
        assert_eq!(checkbox_offset("1. [X] done\n", 0), Some(3));
    }

    #[test]
    fn checkbox_offset_handles_crlf_and_cyrillic() {
        // The offset is a byte position into the document, so the CRLF and the
        // multibyte text after the marker must not shift it.
        assert_eq!(checkbox_offset("- [ ] задача\r\n", 0), Some(2));
        assert_eq!(checkbox_offset("  1. [x] пункт\r\n", 40), Some(45));
        assert_eq!(checkbox_offset("- [x] \u{1F600} done\n", 7), Some(9));
    }
}

#[cfg(test)]
mod typography_tests {
    use super::{
        heading_content, heading_size, inline_code_refinement, preview_font_family,
        preview_text_style, Typography,
    };
    use gpui_kit::component::text::TextViewStyle;
    use gpui_kit::component::theme::ThemeColor;
    use gpui_kit::px;
    use mdpad_core::config::PreviewConfig;
    use mdpad_core::theme::Tokens;

    fn tokens() -> Tokens {
        Tokens::from_palette(&ThemeColor::light())
    }

    fn resolve(preview: &PreviewConfig, body: f32) -> Typography {
        Typography::from_config(preview, body)
    }

    fn family(style: &gpui_kit::StyleRefinement) -> Option<String> {
        style.text.font_family.as_ref().map(|font| font.to_string())
    }

    /// VIS-06: the read-mode body font resolves to the document's mono family
    /// by default (Standard) but an explicit `[preview] font_family` still wins
    /// (Tuff). This is the value pinned on the body `TextView`.
    #[test]
    fn body_font_is_the_document_mono_unless_preview_overrides() {
        // Standard defaults: no [preview] override -> the Document tab's mono
        // font, so read mode is fully monospaced.
        assert_eq!(
            preview_font_family(&PreviewConfig::default(), "JetBrains Mono"),
            "JetBrains Mono"
        );
        // An explicit override (Tuff sets this) takes precedence.
        let tuff = PreviewConfig {
            font_family: Some("JetBrains Mono".to_owned()),
            ..Default::default()
        };
        assert_eq!(preview_font_family(&tuff, "Noto Sans"), "JetBrains Mono");
        // The mono toggles for code are independent of the body resolution:
        // they do not feed it, so code behaviour is left untouched.
        let with_code = PreviewConfig {
            mono_code_blocks: Some(true),
            mono_inline_code: Some(true),
            ..Default::default()
        };
        assert_eq!(
            preview_font_family(&with_code, "JetBrains Mono"),
            "JetBrains Mono"
        );
    }

    /// VIS-04: `heading_scale = 1.0` is the body size, not 1.9 x a fixed 14 px
    /// base — the fixed base is what made "no scaling" unreachable.
    #[test]
    fn heading_scale_one_is_the_body_size_for_every_level() {
        for level in 1..=6 {
            assert_eq!(
                heading_size(level, 14.0, 1.0),
                14.0,
                "H{level} at scale 1.0 must be the body size"
            );
            assert_eq!(heading_size(level, 16.0, 1.0), 16.0);
        }
    }

    /// The documented formula:
    /// `size(level) = body * (1 + (scale - 1) * 2^(1 - level))`.
    #[test]
    fn heading_scale_is_measured_against_the_document_size() {
        let body = 16.0;
        // H1 is exactly scale x body.
        assert_eq!(heading_size(1, body, 1.5), 24.0);
        assert_eq!(heading_size(1, body, 2.0), 32.0);
        // Each deeper level halves the extra size above the body.
        assert_eq!(heading_size(2, body, 1.5), 20.0);
        assert_eq!(heading_size(3, body, 1.5), 18.0);
        assert_eq!(heading_size(4, body, 1.5), 17.0);
        assert_eq!(heading_size(5, body, 1.5), 16.5);
        assert_eq!(heading_size(6, body, 1.5), 16.25);
        // 2.0 is the engine's built-in ladder for H1..H4.
        assert_eq!(heading_size(2, body, 2.0), 24.0);
        assert_eq!(heading_size(3, body, 2.0), 20.0);
        assert_eq!(heading_size(4, body, 2.0), 18.0);
    }

    /// A heading smaller than the text it heads is not a heading size, so the
    /// scale bottoms out at the body size instead of at some hidden factor.
    #[test]
    fn heading_scale_below_one_still_yields_the_body_size() {
        for level in 1..=6 {
            assert_eq!(heading_size(level, 14.0, 0.5), 14.0);
            assert_eq!(heading_size(level, 14.0, 0.0), 14.0);
        }
    }

    /// `[preview]` left at its defaults is the rendering from before the
    /// options existed: no scale, no marks, no rules, no mono pins.
    #[test]
    fn defaults_are_the_engine_rendering() {
        let typography = resolve(&PreviewConfig::default(), 14.0);
        assert_eq!(typography.heading_scale, None);
        assert!(!typography.heading_marks);
        assert!(!typography.heading_rules);
        assert!(!typography.mono_task_markers);
        assert!(!typography.mono_code_blocks);
        assert!(!typography.mono_inline_code);

        let style = preview_text_style(&typography, &tokens(), "JetBrains Mono", None);
        // No pinned heading size: the engine scales headings with the body.
        assert!(style.heading_font_size.is_none());
        assert_eq!(
            style.heading_base_font_size,
            TextViewStyle::default().heading_base_font_size
        );
        assert_eq!(family(&style.code_block), None);
        assert_eq!(
            family(&inline_code_refinement(&typography, "JetBrains Mono")),
            None
        );
        // The token colours are applied regardless of the options.
        assert_eq!(style.inline_code.background_color, Some(tokens().code_bg));
        assert!(style.code_block.background.is_some());
    }

    /// A set scale pins the base to the document size and resolves every level
    /// through the formula.
    #[test]
    fn a_set_scale_pins_headings_to_the_document_size() {
        let flat = PreviewConfig {
            heading_scale: Some(1.0),
            ..Default::default()
        };
        let style = preview_text_style(&resolve(&flat, 15.0), &tokens(), "JetBrains Mono", None);
        assert_eq!(style.heading_base_font_size, px(15.0));
        let heading = style
            .heading_font_size
            .as_ref()
            .expect("a scale installs a heading resolver");
        for level in 1..=6u8 {
            assert_eq!(heading(level, px(15.0)), px(15.0));
        }

        let scaled = PreviewConfig {
            heading_scale: Some(1.5),
            ..Default::default()
        };
        let style = preview_text_style(&resolve(&scaled, 15.0), &tokens(), "JetBrains Mono", None);
        let heading = style.heading_font_size.as_ref().unwrap();
        assert_eq!(heading(1, px(15.0)), px(22.5));
        assert_eq!(heading(2, px(15.0)), px(18.75));
    }

    /// The engine's 14 px base is irrelevant once a scale is set: the resolver
    /// is anchored on the base it is handed, which is the document size.
    #[test]
    fn heading_base_comes_from_the_document_size() {
        let flat = PreviewConfig {
            heading_scale: Some(1.0),
            ..Default::default()
        };
        let style = preview_text_style(&resolve(&flat, 20.0), &tokens(), "JetBrains Mono", None);
        let heading = style.heading_font_size.as_ref().unwrap();
        assert_eq!(heading(1, px(20.0)), px(20.0));
        assert_eq!(heading(1, px(99.0)), px(99.0));
    }

    /// The mono toggles pin a family; off leaves the engine's own choice.
    #[test]
    fn mono_toggles_pin_the_configured_family() {
        let preview = PreviewConfig {
            mono_code_blocks: Some(true),
            mono_inline_code: Some(true),
            ..Default::default()
        };
        let typography = resolve(&preview, 14.0);
        let style = preview_text_style(&typography, &tokens(), "JetBrains Mono", None);
        assert_eq!(family(&style.code_block).as_deref(), Some("JetBrains Mono"));
        assert_eq!(
            family(&inline_code_refinement(&typography, "JetBrains Mono")).as_deref(),
            Some("JetBrains Mono")
        );
    }

    #[test]
    fn heading_content_strips_the_marks_but_keeps_the_title() {
        assert_eq!(heading_content("## Title\n", 2), "Title");
        assert_eq!(heading_content("###### Deep\n", 6), "Deep");
        assert_eq!(heading_content("#  spaced  \n", 1), "spaced");
        assert_eq!(heading_content("Title\n===\n", 1), "Title");
        assert_eq!(heading_content("Title\n-----\n", 2), "Title");
        // A `#` inside the title is not a mark.
        assert_eq!(heading_content("# C# notes\n", 1), "C# notes");
        assert_eq!(heading_content("### # Title\n", 3), "# Title");
    }

    #[test]
    fn inline_svg_block_rewrites_to_data_url_and_keeps_checkbox_offsets() {
        let src = "Intro\n<svg width=\"10\" height=\"10\">\n\n  <rect width=\"10\" height=\"10\"/>\n</svg>\n- [ ] task\n";
        let (rewritten, map) = super::wikilink_images_mapped(src);
        assert!(
            rewritten.contains("![svg](data:image/svg+xml;base64,"),
            "{rewritten}"
        );
        let rewritten_task = rewritten.find("- [ ] task").expect("task present");
        let orig_task = src.find("- [ ] task").expect("orig task");
        assert_eq!(map.to_original(rewritten_task), orig_task);
    }
}
