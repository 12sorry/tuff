//! Declarative window layout.
//!
//! Users may replace the chrome with `~/.config/mdpad/layout.json`: a tree of
//! containers, static text, dividers and slots. Slots embed the live parts of
//! the app: `toolbar`, `workspace` (sidebar + editor + preview) and `status`.
//!
//! ```json
//! {
//!   "type": "column",
//!   "style": { "background": "#f4f1ea", "padding": 6, "gap": 6 },
//!   "children": [
//!     { "type": "slot", "slot": "status" },
//!     { "type": "slot", "slot": "toolbar" },
//!     { "type": "slot", "slot": "workspace", "style": { "flex": 1.0 } }
//!   ]
//! }
//! ```

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::Deserialize;

use crate::config::{Config, UiConfig};

#[derive(Clone, Debug, Deserialize)]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub style: Style,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub slot: Option<String>,
    /// Image path for `image` nodes.
    #[serde(default)]
    pub src: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Style {
    pub background: Option<String>,
    pub color: Option<String>,
    pub border: Option<String>,
    pub padding: Option<f32>,
    pub gap: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub flex: Option<f32>,
    pub radius: Option<f32>,
    pub font_size: Option<f32>,
    pub font_family: Option<String>,
    /// `light`, `regular`, `medium`, `semibold`, `bold`.
    pub weight: Option<String>,
    pub align: Option<String>,
    pub justify: Option<String>,
    pub opacity: Option<f32>,
    pub shadow: Option<bool>,
    pub border_width: Option<f32>,
    /// Background image for any container.
    pub image: Option<String>,
    /// `fill`, `contain`, `cover`, `scale_down`, `none`.
    pub image_fit: Option<String>,
    pub image_opacity: Option<f32>,
    /// Number of columns for `grid` containers.
    pub columns: Option<u32>,
    /// Absolute positioning for children of `absolute` containers.
    pub absolute: Option<bool>,
    pub left: Option<f32>,
    pub top: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    /// Neon glow colour; replaces the neutral shadow when set.
    pub glow: Option<String>,
    pub glow_blur: Option<f32>,
    pub glow_spread: Option<f32>,
    pub glow_alpha: Option<f32>,
    /// Two-stop gradient background: `["#0b1a2a", "#05070c"]`.
    pub gradient: Option<Vec<String>>,
    pub gradient_angle: Option<f32>,
    /// Ambient animation: `pulse`, `blink`, `scan`, `fade`.
    pub animate: Option<String>,
    /// Seconds per cycle (default 3.0).
    pub animate_speed: Option<f32>,
    /// Intensity 0..1 (default 0.35).
    pub animate_amount: Option<f32>,
}

pub fn layout_path() -> PathBuf {
    crate::config::config_dir().join("layout.json")
}

fn slot(name: &str, flex: bool) -> Node {
    Node {
        kind: "slot".to_owned(),
        style: Style {
            flex: if flex { Some(1.0) } else { None },
            ..Default::default()
        },
        children: Vec::new(),
        text: None,
        slot: Some(name.to_owned()),
        src: None,
    }
}

/// The built-in layout, used when `layout.json` is absent.
///
/// It respects `[layout] toolbar_position` / `status_position` so existing
/// configs keep working.
pub fn default_spec(config: &Config) -> Node {
    let mut children = Vec::new();
    let status_first = config.layout.status_position == "top";
    let toolbar_bottom = config.layout.toolbar_position == "bottom";

    if status_first {
        children.push(slot("status", false));
    }
    if !toolbar_bottom {
        children.push(slot("toolbar", false));
    }
    children.push(slot("workspace", true));
    if toolbar_bottom {
        children.push(slot("toolbar", false));
    }
    if !status_first {
        children.push(slot("status", false));
    }

    Node {
        kind: "column".to_owned(),
        style: Style::default(),
        children,
        text: None,
        slot: None,
        src: None,
    }
}

/// Explicit width of a slot anywhere in the tree, if the layout sets one.
pub fn slot_width(node: &Node, name: &str) -> Option<f32> {
    if node.kind == "slot" && node.slot.as_deref() == Some(name) {
        return node.style.width;
    }
    node.children
        .iter()
        .find_map(|child| slot_width(child, name))
}

/// Geometry of the content column inside one workspace pane.
///
/// The workspace slot hands each pane its own width; this is the single source
/// of truth for the `left` / `center` / `full` modes so the editor and the
/// preview agree. `padding` is `layout.editor_padding` and `cap` is
/// `layout.preview_max_width` (already clamped).
///
/// Rules:
/// * the padding is inset once per side — a pane too narrow for it gets the
///   rest of the pane instead of laying out at the padding minimum;
/// * `cap` bounds the column in `left` and `center`, `full` spans the padded
///   width;
/// * `center` centres the column on the pane, `left` and `full` hug its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentColumn {
    /// Inset from the pane's start edge to the column's start edge.
    pub padding: f32,
    /// Column width.
    pub width: f32,
    /// Whether the column is centred rather than hugging the start edge.
    pub centered: bool,
}

impl ContentColumn {
    pub fn new(pane: f32, align: &str, padding: f32, cap: f32) -> Self {
        let padding = padding.min((pane / 4.0).max(0.0)).max(0.0);
        let inner = (pane - 2.0 * padding).max(0.0);
        let centered = align == "center";
        let width = if align == "full" {
            inner
        } else {
            inner.min(cap)
        };
        Self {
            padding,
            width,
            centered,
        }
    }

    /// Offset of the column's start edge from the pane's start edge.
    pub fn offset(&self, pane: f32) -> f32 {
        let inner = (pane - 2.0 * self.padding).max(0.0);
        if self.centered {
            self.padding + (inner - self.width) / 2.0
        } else {
            self.padding
        }
    }
}

pub fn load(config: &Config) -> Node {
    if let Some(theme) = crate::themes::active() {
        if let Some(mut root) = theme_tree(&theme) {
            resolve_theme_paths(&mut root, &theme.dir);
            return root;
        }
        return default_spec(config);
    }
    fs::read_to_string(layout_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(|| default_spec(config))
}

fn theme_tree(theme: &crate::themes::Theme) -> Option<Node> {
    if theme.layout.node.is_empty() {
        return None;
    }
    let mut by_parent: std::collections::HashMap<Option<String>, Vec<&crate::themes::TomlNode>> =
        std::collections::HashMap::new();
    for node in &theme.layout.node {
        by_parent.entry(node.parent.clone()).or_default().push(node);
    }
    let root = theme
        .layout
        .node
        .iter()
        .find(|node| node.parent.is_none() && node.id == "root")
        .or_else(|| theme.layout.node.iter().find(|node| node.parent.is_none()))?;
    let mut used = std::collections::HashSet::new();
    used.insert(root.id.clone());
    Some(build_theme_node(root, &by_parent, &mut used, 0))
}

fn build_theme_node(
    node: &crate::themes::TomlNode,
    by_parent: &std::collections::HashMap<Option<String>, Vec<&crate::themes::TomlNode>>,
    used: &mut std::collections::HashSet<String>,
    depth: usize,
) -> Node {
    let mut children_nodes = Vec::new();
    if depth < 64 {
        if let Some(children) = by_parent.get(&Some(node.id.clone())) {
            for child in children {
                if used.insert(child.id.clone()) {
                    children_nodes.push(build_theme_node(child, by_parent, used, depth + 1));
                }
            }
        }
    }
    Node {
        kind: node.kind.clone(),
        style: node.style.clone(),
        children: children_nodes,
        text: node.text.clone(),
        slot: node.slot.clone(),
        src: node.src.clone(),
    }
}

fn resolve_theme_paths(node: &mut Node, base: &std::path::Path) {
    if let Some(image) = node.style.image.clone() {
        let path = std::path::Path::new(&image);
        if !path.is_absolute() {
            node.style.image = Some(base.join(path).to_string_lossy().into_owned());
        }
    }
    if let Some(src) = node.src.clone() {
        let path = std::path::Path::new(&src);
        if !path.is_absolute() {
            node.src = Some(base.join(path).to_string_lossy().into_owned());
        }
    }
    for child in &mut node.children {
        resolve_theme_paths(child, base);
    }
}

pub struct Parts {
    pub toolbar: Option<AnyElement>,
    pub workspace: Option<AnyElement>,
    pub status: Option<AnyElement>,
}

pub fn render_root(
    node: &Node,
    parts: &mut Parts,
    colors: &ThemeColor,
    ui: &UiConfig,
    viewport: (f32, f32),
) -> AnyElement {
    render_node(node, parts, colors, ui, true, Some(viewport))
}

pub fn render(node: &Node, parts: &mut Parts, colors: &ThemeColor, ui: &UiConfig) -> AnyElement {
    render_node(node, parts, colors, ui, false, None)
}

fn weight(name: Option<&str>) -> Option<FontWeight> {
    match name? {
        "light" => Some(FontWeight::LIGHT),
        "regular" => Some(FontWeight::NORMAL),
        "medium" => Some(FontWeight::MEDIUM),
        "semibold" => Some(FontWeight::SEMIBOLD),
        "bold" => Some(FontWeight::BOLD),
        _ => None,
    }
}

/// Whether transitions and ambient animations run at all.
///
/// `transition_ms < 1` means the user asked for an instant UI. The app's
/// layout fade already uses this rule; ambient animations must use the same
/// one, otherwise Tuff (`transition_ms = 0.0`) still pulses and slides on the
/// first frame. A skipped animation paints its resting state immediately and
/// schedules no intermediate frames.
pub fn transition_animates(transition_ms: f32) -> bool {
    transition_ms >= 1.0
}

/// Which side the toolbar's single 1px border belongs on: the side facing
/// the workspace it closes.
///
/// With `toolbar_in_editor` the bar is always rendered at the top of the
/// workspace header row, so `toolbar_position` no longer moves it — and must
/// not flip its border to the window's top edge, which would leave a missing
/// line under the bar in the header. Both other combinations keep the usual
/// rule: a bottom bar closes from above, a top bar closes from below.
pub fn toolbar_border_at_bottom(toolbar_position: &str, toolbar_in_editor: bool) -> bool {
    toolbar_position == "bottom" && !toolbar_in_editor
}

/// How a layout node clips its children.
///
/// This is a structural property only: GPUI's painter clips the node's own
/// background to its rounded box, but nothing here clips what a node *contains*
/// unless the node says so — whether a glow or a
/// gradient looks right at a rounded corner needs a display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildClip {
    None,
    Hidden,
    ScrollY,
}

/// The clip a node applies to its children, derived from its kind.
///
/// Only slot wrappers (`overflow_hidden`) and `scroll` containers
/// (`overflow_y_scrollbar`) clip. A rounded node with `glow` or `gradient`
/// does **not** clip its children: the glow is a shadow painted outside the
/// box by design and the gradient is only the node's own background.
pub fn child_clip(node: &Node) -> ChildClip {
    match node.kind.as_str() {
        "slot" => ChildClip::Hidden,
        "scroll" => ChildClip::ScrollY,
        _ => ChildClip::None,
    }
}

/// Apply the ambient animation described by `style` to `element`.
///
/// When `transition_ms` is below 1 the animation is skipped entirely: the
/// element is returned in its final/resting state and no frames are scheduled.
pub fn animate(
    element: Div,
    kind: &str,
    style: &Style,
    colors: &ThemeColor,
    key: &str,
    transition_ms: f32,
) -> AnyElement {
    if !transition_animates(transition_ms) {
        return element.into_any_element();
    }
    let speed = style.animate_speed.unwrap_or(3.0).clamp(0.2, 20.0);
    let amount = style.animate_amount.unwrap_or(0.35).clamp(0.0, 1.0);
    let id = format!("layout-anim-{key}");
    let glow = style
        .glow
        .as_ref()
        .map(|glow| crate::theme::color(&Some(glow.clone()), colors.primary));
    let glow_alpha = style.glow_alpha.unwrap_or(0.55).clamp(0.0, 1.0);
    let blur = style.glow_blur.unwrap_or(24.0).clamp(0.0, 96.0);
    let spread = style.glow_spread.unwrap_or(0.0).clamp(-32.0, 32.0);

    match kind {
        "fade" => {
            let animation =
                Animation::new(Duration::from_secs_f32(speed)).with_easing(ease_out_quint());
            element
                .with_animation(id, animation, move |element, value| {
                    element.opacity(value.clamp(0.0, 1.0))
                })
                .into_any_element()
        }
        "blink" => {
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(12.0)
                .repeat();
            let low = 1.0 - amount;
            element
                .with_animation(id, animation, move |element, value| {
                    let wave = 0.5 - 0.5 * (value * std::f32::consts::TAU).cos();
                    element.opacity(low + (1.0 - low) * wave)
                })
                .into_any_element()
        }
        "slide" | "slide_right" | "slide_up" | "slide_down" => {
            let animation =
                Animation::new(Duration::from_secs_f32(speed)).with_easing(ease_out_quint());
            let distance = 18.0;
            let direction = kind.to_owned();
            element
                .with_animation(id, animation, move |element, value| {
                    let progress = value.clamp(0.0, 1.0);
                    let offset = (1.0 - progress) * distance;
                    let element = element.opacity(progress);
                    match direction.as_str() {
                        "slide_right" => element.mr(px(-offset)),
                        "slide_up" => element.mt(px(offset)),
                        "slide_down" => element.mb(px(offset)),
                        _ => element.ml(px(-offset)),
                    }
                })
                .into_any_element()
        }
        "scan" => {
            let color = glow.unwrap_or(colors.primary);
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(20.0)
                .repeat();
            element
                .with_animation(id, animation, move |element, value| {
                    element.relative().child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(value))
                            .h(px(1.0))
                            .bg(color)
                            .opacity(0.45),
                    )
                })
                .into_any_element()
        }
        _ => {
            let animation = Animation::new(Duration::from_secs_f32(speed))
                .with_max_fps(12.0)
                .repeat();
            match glow {
                Some(color) => element
                    .with_animation(id, animation, move |element, value| {
                        let wave = 0.5 - 0.5 * (value * std::f32::consts::TAU).cos();
                        let alpha = glow_alpha * (1.0 - amount + amount * wave);
                        element.shadow(vec![
                            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha))
                                .blur_radius(px(blur * 0.35))
                                .spread_radius(px(spread)),
                            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha * 0.55))
                                .blur_radius(px(blur))
                                .spread_radius(px(spread + blur * 0.15)),
                        ])
                    })
                    .into_any_element(),
                None => element
                    .with_animation(id, animation, move |element, value| {
                        let wave = 0.5 - 0.5 * (value * std::f32::consts::TAU).cos();
                        element.opacity(1.0 - amount * 0.5 * (1.0 - wave))
                    })
                    .into_any_element(),
            }
        }
    }
}

fn position<T: Styled + Sized>(mut element: T, style: &Style, is_root: bool) -> T {
    let positioned = style.absolute.unwrap_or(false)
        || style.left.is_some()
        || style.top.is_some()
        || style.right.is_some()
        || style.bottom.is_some();
    if !positioned || is_root {
        return element;
    }
    element = element.absolute();
    if let Some(left) = style.left {
        element = element.left(px(left));
    }
    if let Some(top) = style.top {
        element = element.top(px(top));
    }
    if let Some(right) = style.right {
        element = element.right(px(right));
    }
    if let Some(bottom) = style.bottom {
        element = element.bottom(px(bottom));
    }
    element
}

/// Corner radius a layout node paints: its own `radius`, else the theme's.
///
/// `layout.json` / `layout.toml` nodes used to fall back to zero and to round
/// only when they also had a border, so a themed layout and the widgets beside
/// it disagreed about what "the radius" is.
pub fn node_radius(style: &Style, ui: &UiConfig) -> f32 {
    style.radius.unwrap_or(ui.radius).clamp(0.0, 64.0)
}

fn apply_frame<T: Styled + Sized>(
    mut element: T,
    style: &Style,
    colors: &ThemeColor,
    ui: &UiConfig,
) -> T {
    element = element
        .gap(px(style.gap.unwrap_or(0.0)))
        .text_size(px(style.font_size.unwrap_or(ui.regular())))
        .text_color(crate::theme::color(&style.color, colors.foreground));
    if let Some(family) = &style.font_family {
        element = element.font_family(family.clone());
    }
    if let Some(weight) = weight(style.weight.as_deref()) {
        element = element.font_weight(weight);
    }
    if let Some(stops) = style.gradient.as_ref().filter(|stops| stops.len() >= 2) {
        let from = crate::theme::color(&Some(stops[0].clone()), colors.background);
        let to = crate::theme::color(&Some(stops[1].clone()), colors.background);
        element = element.bg(linear_gradient(
            style.gradient_angle.unwrap_or(180.0),
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        ));
    } else if style.background.is_some() {
        element = element.bg(crate::theme::color(&style.background, colors.background));
    }
    if style.border.is_some() {
        let width = style.border_width.unwrap_or(1.0).clamp(0.5, 8.0);
        element = element
            .border(px(width))
            .border_color(crate::theme::color(&style.border, colors.border));
    }
    // The radius is independent of the border: a panel without a 1px frame
    // still rounds its corners, and a node that does not name one follows the
    // theme (`ui.radius`), the same value the widgets use. Falling back to
    // zero here was what gave HUD two radius scales — 4 on layout nodes and 7
    // on every control (VIS-01 / N-10).
    element = element.rounded(px(node_radius(style, ui)));
    if let Some(opacity) = style.opacity {
        element = element.opacity(opacity.clamp(0.0, 1.0));
    }
    if let Some(glow) = &style.glow {
        let alpha = style.glow_alpha.unwrap_or(0.55).clamp(0.0, 1.0);
        let color = crate::theme::color(&Some(glow.clone()), colors.primary);
        let blur = style.glow_blur.unwrap_or(24.0).clamp(0.0, 96.0);
        let spread = style.glow_spread.unwrap_or(0.0).clamp(-32.0, 32.0);
        element = element.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha))
                .blur_radius(px(blur * 0.35))
                .spread_radius(px(spread)),
            BoxShadow::new(px(0.0), px(0.0), color.opacity(alpha * 0.55))
                .blur_radius(px(blur))
                .spread_radius(px(spread + blur * 0.15)),
        ]);
    } else if style.shadow.unwrap_or(false) {
        element = element.shadow_lg();
    }
    if let Some(padding) = style.padding {
        element = element.p(px(padding));
    }
    if let Some(width) = style.width {
        // A fixed width is the intended size, not a licence to overflow. When
        // the row is narrower than the sum of its fixed children (HUD rails
        // 192 + 252 at the 720 px window minimum), the child has to give way,
        // otherwise the `flex: 1.0` slot beside it is squeezed to nothing and
        // paints its content outside the window (VIS-08). `min_w(0)` drops the
        // automatic min-content floor that would otherwise veto the shrink;
        // the width still wins whenever there is room.
        element = element.w(px(width)).min_w(px(0.0));
        if style.flex.is_none() {
            element = element.flex_shrink(1.0);
        }
    }
    if let Some(height) = style.height {
        element = element.h(px(height));
    }
    if let Some(flex) = style.flex {
        element = element
            .flex_grow(flex)
            .flex_basis(px(0.0))
            .min_w(px(0.0))
            .min_h(px(0.0));
    }
    match style.justify.as_deref() {
        Some("center") => element = element.justify_center(),
        Some("end") => element = element.justify_end(),
        Some("between") => element = element.justify_between(),
        _ => {}
    }
    match style.align.as_deref() {
        Some("center") => element = element.items_center(),
        Some("end") => element = element.items_end(),
        _ => {}
    }
    element
}

fn render_node(
    node: &Node,
    parts: &mut Parts,
    colors: &ThemeColor,
    ui: &UiConfig,
    is_root: bool,
    viewport: Option<(f32, f32)>,
) -> AnyElement {
    let style = &node.style;
    let color = crate::theme::color(&style.color, colors.foreground);
    let border = crate::theme::color(&style.border, colors.border);

    match node.kind.as_str() {
        "text" => {
            let mut label = div()
                .text_size(px(style.font_size.unwrap_or(ui.regular())))
                .text_color(color)
                .child(node.text.clone().unwrap_or_default());
            if let Some(family) = &style.font_family {
                label = label.font_family(family.clone());
            }
            if let Some(weight) = weight(style.weight.as_deref()) {
                label = label.font_weight(weight);
            }
            if let Some(padding) = style.padding {
                label = label.p(px(padding));
            }
            position(label, style, is_root).into_any_element()
        }
        "divider" => position(
            div().w_full().h(px(style.height.unwrap_or(1.0))).bg(border),
            style,
            is_root,
        )
        .into_any_element(),
        "image" => {
            let Some(src) = node.src.as_deref() else {
                return empty();
            };
            let mut image = img(image_path(src))
                .object_fit(object_fit(style.image_fit.as_deref()))
                .rounded(px(node_radius(style, ui)));
            image = match (style.width, style.height) {
                // Same rule as `apply_frame`: a fixed image may not push its
                // column wider than the space it was given.
                (Some(width), Some(height)) => image.w(px(width)).h(px(height)).min_w(px(0.0)),
                (Some(width), None) => image.w(px(width)).min_w(px(0.0)).flex_shrink(1.0),
                (None, Some(height)) => image.h(px(height)),
                (None, None) => image.w(px(160.)).h(px(90.)),
            };
            if let Some(opacity) = style.opacity.or(style.image_opacity) {
                image = image.opacity(opacity.clamp(0.0, 1.0));
            }
            position(image, style, is_root).into_any_element()
        }
        "slot" => {
            let inner = match node.slot.as_deref() {
                Some("toolbar") => parts.toolbar.take().unwrap_or_else(empty),
                Some("workspace") => parts.workspace.take().unwrap_or_else(empty),
                Some("status") => parts.status.take().unwrap_or_else(empty),
                _ => empty(),
            };
            let mut wrapper = apply_frame(div().flex().flex_col(), style, colors, ui);
            if matches!(child_clip(node), ChildClip::Hidden) {
                wrapper = wrapper.overflow_hidden();
            }
            let wrapper = wrapper.child(inner);
            match style.animate.as_deref() {
                Some(kind) => animate(
                    wrapper,
                    kind,
                    style,
                    colors,
                    &format!("slot-{}-{:p}", node.slot.as_deref().unwrap_or("none"), node),
                    ui.transition_ms,
                ),
                None => wrapper.into_any_element(),
            }
        }
        _ => {
            let grid = node.kind == "grid";
            let absolute_layer = node.kind == "absolute";
            let scroll = node.kind == "scroll";
            let column = node.kind == "column" || scroll;
            let mut container = if column {
                div().flex().flex_col()
            } else {
                div().flex().flex_row()
            };
            if grid {
                container = container.flex_wrap();
            }
            if absolute_layer {
                container = container.relative();
            }

            container = apply_frame(container, style, colors, ui);
            if is_root {
                container = match viewport {
                    Some((width, height)) => container.w(px(width)).h(px(height)),
                    None => container.size_full(),
                };
            }
            container = position(container, style, is_root);
            if let Some(image) = style.image.as_deref() {
                container = container.relative();
                let mut layer = img(image_path(image))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .object_fit(object_fit(style.image_fit.as_deref()));
                if let Some(opacity) = style.image_opacity {
                    layer = layer.opacity(opacity.clamp(0.0, 1.0));
                }
                container = container.child(layer);
            }
            let columns = style.columns.unwrap_or(1).max(1);
            for child in &node.children {
                let element = render_node(child, parts, colors, ui, false, None);
                if grid && columns > 1 {
                    container = container.child(
                        div()
                            .w(relative(1.0 / columns as f32))
                            .flex_shrink_0()
                            .child(element),
                    );
                } else {
                    container = container.child(element);
                }
            }
            if !scroll {
                if let Some(kind) = style.animate.as_deref() {
                    return animate(
                        container,
                        kind,
                        style,
                        colors,
                        &format!("node-{:p}", node),
                        ui.transition_ms,
                    );
                }
            }
            match child_clip(node) {
                ChildClip::ScrollY => container.overflow_y_scrollbar().into_any_element(),
                ChildClip::Hidden => container.overflow_hidden().into_any_element(),
                ChildClip::None => container.into_any_element(),
            }
        }
    }
}

fn image_path(src: &str) -> PathBuf {
    let path = PathBuf::from(src);
    if path.is_absolute() {
        path
    } else {
        crate::config::config_dir().join(path)
    }
}

fn object_fit(fit: Option<&str>) -> ObjectFit {
    match fit.unwrap_or("contain") {
        "fill" => ObjectFit::Fill,
        "cover" => ObjectFit::Cover,
        "scale_down" => ObjectFit::ScaleDown,
        "none" => ObjectFit::None,
        _ => ObjectFit::Contain,
    }
}

fn empty() -> AnyElement {
    div().into_any_element()
}
