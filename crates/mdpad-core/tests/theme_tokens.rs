//! The sidebar's secondary caption text uses `Tokens::secondary_fg`.
//!
//! D3's baseline capture showed the small hint line under «Настройки» was
//! barely readable. The fix is a token, not a hardcoded colour, so a theme
//! can override it — but the derived default must clear a real contrast
//! floor in *both* modes, which is pure arithmetic and testable headless.

use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{rgb, Hsla};
use mdpad_core::theme::{apply_palette, PaletteOverride, Tokens};

fn linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(color: Hsla) -> f32 {
    let c = color.to_rgb();
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (hi, lo) = match luminance(a) >= luminance(b) {
        true => (luminance(a), luminance(b)),
        false => (luminance(b), luminance(a)),
    };
    (hi + 0.05) / (lo + 0.05)
}

/// The standard palette from `theme.toml` (the one in the baseline capture).
fn standard(dark: bool) -> PaletteOverride {
    if dark {
        PaletteOverride {
            background: Some("#141413".into()),
            foreground: Some("#f2efe9".into()),
            muted_foreground: Some("#9a948b".into()),
            ..Default::default()
        }
    } else {
        PaletteOverride {
            background: Some("#f7f6f3".into()),
            foreground: Some("#1c1a17".into()),
            muted_foreground: Some("#6f6a62".into()),
            ..Default::default()
        }
    }
}

#[test]
fn secondary_caption_token_is_high_contrast_in_light_and_dark() {
    for dark in [false, true] {
        let palette = standard(dark);
        let mut colors = *ThemeColor::light();
        apply_palette(&mut colors, &palette, dark);
        let tokens = Tokens::resolve(&colors, &palette);
        let secondary = contrast(tokens.secondary_fg, colors.background);
        let muted = contrast(colors.muted_foreground, colors.background);
        assert!(
            secondary >= 7.0,
            "{} secondary_fg is only {secondary:.2}:1 on the panel background",
            if dark { "dark" } else { "light" }
        );
        assert!(
            secondary > muted,
            "{} secondary_fg ({secondary:.2}:1) is no better than muted_foreground ({muted:.2}:1)",
            if dark { "dark" } else { "light" }
        );
        // Still distinct from primary text: a theme override can opt out.
        assert_ne!(tokens.secondary_fg, colors.foreground);
    }
}

#[test]
fn an_explicit_theme_override_wins() {
    let palette = PaletteOverride {
        secondary_fg: Some("#123456".into()),
        ..Default::default()
    };
    let colors = *ThemeColor::light();
    let tokens = Tokens::resolve(&colors, &palette);
    assert_eq!(tokens.secondary_fg, rgb(0x123456).into());
}

/// A theme's `[preview]` block reaches the config through one helper: the
/// manual field-by-field copy it replaced silently dropped `math_scale`.
#[test]
fn theme_preview_block_propagates_math_scale() {
    let layout: mdpad_core::themes::ThemeLayout =
        toml::from_str("[meta]\nname = \"T\"\n[preview]\nmath_scale = 1.6\nheading_scale = 1.2\n")
            .expect("layout parses");
    let mut config = mdpad_core::config::Config::default();
    layout.apply_config(&mut config);
    assert_eq!(config.preview.math_scale, Some(1.6));
    assert_eq!(config.preview.heading_scale, Some(1.2));
}
