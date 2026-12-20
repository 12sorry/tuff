//! `tuff-live` [`BlockWidgetProvider`] implementation for `mdpad`.
//!
//! Renders standalone images (`![alt](path)` and `![[img.png|300]]`), WASM
//! display math (`$$...$$`), and WASM fenced code blocks (`mermaid`, `weather`,
//! custom plugins) directly inside Live Preview.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{
    div, img, px, AnyElement, App, Image, ImageFormat, ImageSource, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, Styled, StyledImage, Window,
};
use tuff_live::{BlockWidgetContext, BlockWidgetProvider, InlineSpan, LineKind};

use crate::config::Config;
use crate::images;
use crate::module::MarkdownEnhancer;

/// Host widget provider wiring `mdpad`'s image loader and WASM enhancers into `tuff-live`.
pub struct MdPadLiveWidgetProvider {
    pub image_base: Option<PathBuf>,
    pub vault_root: Option<PathBuf>,
    pub config: Config,
    pub enhancers: Vec<Arc<dyn MarkdownEnhancer>>,
}

impl BlockWidgetProvider for MdPadLiveWidgetProvider {
    fn handles_images(&self) -> bool {
        true
    }

    fn handles_math(&self) -> bool {
        self.enhancers.iter().any(|e| e.handles_math())
    }

    fn handles_code_fence(&self, lang: &str) -> bool {
        self.enhancers.iter().any(|e| e.handles_code_block(lang))
    }

    fn widget_revision(&self) -> u64 {
        self.enhancers
            .iter()
            .map(|e| e.widget_revision())
            .fold(0u64, u64::wrapping_add)
    }

    fn render_block(
        &self,
        ctx: BlockWidgetContext<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        match &ctx.line_syntax.kind {
            LineKind::MathSingleLine { .. } => {
                if self.handles_math() {
                    if let Some(tex) = ctx.block_body {
                        for enhancer in &self.enhancers {
                            if let Some(el) = enhancer.render_math(
                                tex,
                                true,
                                &self.config,
                                ctx.max_width,
                                window,
                                cx,
                            ) {
                                return Some(
                                    div()
                                        .w_full()
                                        .py(px(6.))
                                        .debug_selector(|| "live-math-widget".to_owned())
                                        .child(el)
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
                return None;
            }
            LineKind::MathFence {
                is_closing,
                closed: true,
                ..
            } => {
                let should_render = (!ctx.active && !*is_closing) || (ctx.active && *is_closing);
                if should_render && self.handles_math() {
                    if let Some(tex) = ctx.block_body {
                        for enhancer in &self.enhancers {
                            if let Some(el) = enhancer.render_math(
                                tex,
                                true,
                                &self.config,
                                ctx.max_width,
                                window,
                                cx,
                            ) {
                                return Some(
                                    div()
                                        .w_full()
                                        .py(px(6.))
                                        .debug_selector(|| "live-math-widget".to_owned())
                                        .child(el)
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
                return None;
            }
            LineKind::CodeFence {
                is_closing,
                closed: true,
                ..
            } => {
                let should_render = (!ctx.active && !*is_closing) || (ctx.active && *is_closing);
                if should_render {
                    if let (Some(lang), Some(code)) = (ctx.block_lang, ctx.block_body) {
                        for enhancer in &self.enhancers {
                            if enhancer.handles_code_block(lang) {
                                if let Some(el) = enhancer.render_code_block(
                                    lang,
                                    code,
                                    &self.config,
                                    ctx.max_width,
                                    window,
                                    cx,
                                ) {
                                    return Some(
                                        div()
                                            .w_full()
                                            .py(px(4.))
                                            .debug_selector(|| "live-code-widget".to_owned())
                                            .child(el)
                                            .into_any_element(),
                                    );
                                }
                            }
                        }
                    }
                }
                return None;
            }
            LineKind::HtmlSvg {
                block_lines,
                closed: true,
            } => {
                let should_render = (!ctx.active && ctx.line_index == block_lines.start)
                    || (ctx.active && ctx.line_index + 1 == block_lines.end);
                if should_render {
                    if let Some(svg_raw) = ctx.block_body.map(str::trim).filter(|s| !s.is_empty()) {
                        let clean = ensure_svg_xmlns(svg_raw);
                        let max_w = ctx.max_width.max(120.0);
                        let (w, h) = svg_display_size(&clean, max_w);
                        let image =
                            Arc::new(Image::from_bytes(ImageFormat::Svg, clean.into_bytes()));
                        return Some(
                            div()
                                .py(px(4.))
                                .debug_selector(|| "live-svg-widget".to_owned())
                                .child(
                                    img(ImageSource::Image(image))
                                        .w(px(w))
                                        .h(px(h))
                                        .object_fit(ObjectFit::Contain),
                                )
                                .into_any_element(),
                        );
                    }
                }
                return None;
            }
            _ => {}
        }

        // Inline / standalone image embeds beneath the line.
        let mut rendered: Vec<AnyElement> = Vec::new();
        for span in &ctx.line_syntax.inlines {
            let InlineSpan::Image {
                alt,
                url,
                is_wikilink,
                ..
            } = span
            else {
                continue;
            };
            let target = ctx.source.get(url.clone()).unwrap_or("").trim();
            if target.is_empty() {
                continue;
            }
            let target_no_hash = target.split('#').next().unwrap_or(target).trim();
            if *is_wikilink && !is_image_extension(target_no_hash) {
                continue;
            }
            let requested_w = if *is_wikilink {
                ctx.source
                    .get(alt.clone())
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .filter(|w| *w >= 24.0)
            } else {
                None
            };
            let source = images::image_source_in_vault(
                target_no_hash,
                self.image_base.as_deref(),
                self.vault_root.as_deref(),
            );
            let max_w = ctx.max_width.max(120.0);
            let (w, h) = match images::local_image_dimensions(
                target_no_hash,
                self.image_base.as_deref(),
                self.vault_root.as_deref(),
            ) {
                Some((iw, ih)) if iw > 0 && ih > 0 => {
                    let nat_w = iw as f32;
                    let nat_h = ih as f32;
                    let target_w = requested_w.unwrap_or(nat_w).min(max_w);
                    let scale = target_w / nat_w;
                    let mut final_w = target_w;
                    let mut final_h = nat_h * scale;
                    const MAX_H: f32 = 480.0;
                    if final_h > MAX_H {
                        let down = MAX_H / final_h;
                        final_w *= down;
                        final_h = MAX_H;
                    }
                    (final_w.max(16.0), final_h.max(16.0))
                }
                _ => {
                    let fallback_w = requested_w.unwrap_or(280.0).min(max_w);
                    (fallback_w, 120.0)
                }
            };
            rendered.push(
                div()
                    .py(px(4.))
                    .debug_selector(|| "live-image-widget".to_owned())
                    .child(img(source).w(px(w)).h(px(h)).object_fit(ObjectFit::Contain))
                    .into_any_element(),
            );
        }

        match rendered.len() {
            0 => None,
            1 => rendered.into_iter().next(),
            _ => Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(rendered)
                    .into_any_element(),
            ),
        }
    }
}

fn is_image_extension(target: &str) -> bool {
    let Some((_, ext)) = target.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tif" | "tiff" | "ico"
    )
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

fn svg_display_size(svg: &str, max_w: f32) -> (f32, f32) {
    let tag_end = svg.find('>').unwrap_or(svg.len());
    let head = &svg[..tag_end];
    let parsed_w = extract_svg_num_attr(head, "width");
    let parsed_h = extract_svg_num_attr(head, "height");
    let (nat_w, nat_h) = match (parsed_w, parsed_h) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (w, h),
        _ => extract_svg_viewbox(head).unwrap_or((280.0, 160.0)),
    };
    let mut w = nat_w.min(max_w);
    let mut h = nat_h * (w / nat_w);
    const MAX_H: f32 = 480.0;
    if h > MAX_H {
        let down = MAX_H / h;
        w *= down;
        h = MAX_H;
    }
    (w.max(16.0), h.max(16.0))
}

fn extract_svg_num_attr(head: &str, name: &str) -> Option<f32> {
    let needle = format!("{name}=");
    let pos = head.find(&needle)?;
    let after = &head[pos + needle.len()..];
    let quote = after.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &after[1..];
    let end = rest.find(quote)?;
    let val = rest[..end].trim().trim_end_matches("px");
    val.parse::<f32>().ok().filter(|v| *v > 0.0)
}

fn extract_svg_viewbox(head: &str) -> Option<(f32, f32)> {
    let pos = head.find("viewBox=")?;
    let after = &head[pos + "viewBox=".len()..];
    let quote = after.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &after[1..];
    let end = rest.find(quote)?;
    let nums: Vec<f32> = rest[..end]
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some((nums[2], nums[3]))
    } else {
        None
    }
}
