//! Theme and typography metrics for `tuff-live`.

use gpui_kit::{rgb, rgba, Hsla};

use crate::syntax::CalloutKind;

/// Colors, fonts, and layout knobs driving `LiveEditor`.
#[derive(Clone, Debug)]
pub struct LiveTheme {
    pub background: Hsla,
    pub foreground: Hsla,
    pub muted_marker: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
    pub code_bg: Hsla,
    pub code_fg: Hsla,
    pub link: Hsla,
    pub quote_bar: Hsla,
    pub hr: Hsla,
    pub highlight_bg: Hsla,
    pub search_match: Hsla,
    pub search_current: Hsla,

    pub font_family: String,
    pub mono_font_family: String,
    pub font_size: f32,
    pub line_height_factor: f32,
    /// Ratio of H1 height to body font size (`1.0` keeps all headings body-sized).
    pub heading_scale: f32,
    /// Keep `#` prefixes visible in `muted_marker` color even on inactive lines.
    pub heading_marks: bool,
    /// Draw a 1px horizontal rule beneath H1/H2 headings.
    pub heading_rules: bool,
    /// Render task checkboxes as monospace `[ ]` / `[x]` instead of glyph boxes.
    pub mono_task_markers: bool,
    /// Label lookup used for callouts that have no explicit custom title.
    pub callout_labels: fn(CalloutKind) -> &'static str,
    pub padding_x: f32,
    pub padding_y: f32,
    /// Draw a block caret instead of a thin 2px vertical beam.
    pub block_cursor: bool,
}

impl Default for LiveTheme {
    fn default() -> Self {
        Self::tuff_dark()
    }
}

impl LiveTheme {
    /// Dark palette with scaled headings and hidden `#` markers on inactive lines.
    pub fn tuff_dark() -> Self {
        Self {
            background: rgb(0x1c1d1b).into(),
            foreground: rgb(0xc9cbc4).into(),
            muted_marker: rgb(0x8d9088).into(),
            accent: rgb(0xe0875a).into(),
            selection: rgba(0xc9cbc440).into(),
            caret: rgb(0xe0875a).into(),
            code_bg: rgb(0x242523).into(),
            code_fg: rgb(0xc9cbc4).into(),
            link: rgb(0xe0875a).into(),
            quote_bar: rgb(0x757871).into(),
            hr: rgb(0x757871).into(),
            highlight_bg: rgba(0xe0875a38).into(),
            search_match: rgba(0xe0875a3d).into(),
            search_current: rgba(0xe0875a75).into(),

            font_family: "JetBrains Mono".to_owned(),
            mono_font_family: "JetBrains Mono".to_owned(),
            font_size: 14.0,
            line_height_factor: 1.71,
            heading_scale: 1.65,
            heading_marks: false,
            heading_rules: true,
            mono_task_markers: false,
            callout_labels: CalloutKind::default_title,
            padding_x: 20.0,
            padding_y: 14.0,
            block_cursor: false,
        }
    }

    /// Light palette with scaled headings and hidden `#` markers on inactive lines.
    pub fn tuff_light() -> Self {
        Self {
            background: rgb(0xe4e5e0).into(),
            foreground: rgb(0x1c1d1b).into(),
            muted_marker: rgb(0x5a5d57).into(),
            accent: rgb(0xa34a1a).into(),
            selection: rgba(0x1c1d1b2e).into(),
            caret: rgb(0xa34a1a).into(),
            code_bg: rgb(0xd8d9d3).into(),
            code_fg: rgb(0x1c1d1b).into(),
            link: rgb(0xa34a1a).into(),
            quote_bar: rgb(0x5a5d57).into(),
            hr: rgb(0x1c1d1b).into(),
            highlight_bg: rgba(0xa34a1a33).into(),
            search_match: rgba(0xa34a1a38).into(),
            search_current: rgba(0xa34a1a66).into(),

            font_family: "JetBrains Mono".to_owned(),
            mono_font_family: "JetBrains Mono".to_owned(),
            font_size: 14.0,
            line_height_factor: 1.71,
            heading_scale: 1.65,
            heading_marks: false,
            heading_rules: true,
            mono_task_markers: false,
            callout_labels: CalloutKind::default_title,
            padding_x: 20.0,
            padding_y: 14.0,
            block_cursor: false,
        }
    }

    /// Brutalist `Tuff Mono` dark preset (flat headings, dimmed `#`, mono `[ ]`/`[x]`).
    pub fn tuff_mono_dark() -> Self {
        Self {
            heading_scale: 1.0,
            heading_marks: true,
            mono_task_markers: true,
            ..Self::tuff_dark()
        }
    }

    /// Brutalist `Tuff Mono` light preset (flat headings, dimmed `#`, mono `[ ]`/`[x]`).
    pub fn tuff_mono_light() -> Self {
        Self {
            heading_scale: 1.0,
            heading_marks: true,
            mono_task_markers: true,
            ..Self::tuff_light()
        }
    }

    /// Heading font size for ATX level `1..=6`.
    pub fn heading_font_size(&self, level: u8) -> f32 {
        let scale = self.heading_scale.max(1.0);
        let level_f = f32::from(level.clamp(1, 6));
        self.font_size * (1.0 + (scale - 1.0) * 2.0_f32.powf(1.0 - level_f))
    }

    /// Line height for a given font size.
    pub fn line_height_for(&self, font_size: f32) -> f32 {
        (font_size * self.line_height_factor).round().max(font_size)
    }
}
