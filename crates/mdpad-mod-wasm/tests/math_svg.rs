//! Inline math: theme colour substitution and baseline geometry.
//!
//! These are pure string/geometry tests: the WASM guest can emit arbitrary SVG,
//! so what is verified is exactly the documented textual substitution and the
//! baseline the inline element is offset by. Pixel placement needs a display.

use mdpad_mod_wasm::{fit_svg, map_svg_colors};

/// A tiny guest SVG in the shape math renderers produce: explicit width/height,
/// several `<text>` runs and the colours a guest typically hardcodes.
const GUEST: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"40\">\
<text font-size=\"20\" y=\"28\" fill=\"currentColor\" stroke=\"black\">a</text>\
<text font-size=\"20\" y=\"28\" fill=\"#000\">b</text>\
<text font-size=\"20\" y=\"28\" fill=\"#000000\">c</text>\
<text font-size=\"20\" y=\"28\" fill=\"rgb(0,0,0)\">d</text>\
<text font-size=\"20\" y=\"28\" fill=\"white\" stroke=\"#fff\">e</text>\
<text font-size=\"20\" y=\"28\" fill=\"#ffffff\">f</text>\
<text font-size=\"20\" y=\"28\" fill=\"rgb(255,255,255)\">g</text>\
</svg>";

fn count(out: &str, needle: &str) -> usize {
    out.matches(needle).count()
}

#[test]
fn current_color_and_black_become_the_theme_foreground() {
    let out = map_svg_colors(GUEST, "#112233", "#aabbcc");
    // currentColor is replaced everywhere; the four black spellings too.
    assert_eq!(count(&out, "currentColor"), 0);
    assert_eq!(count(&out, "black"), 0);
    assert_eq!(count(&out, "#000"), 0);
    assert_eq!(count(&out, "#000000"), 0);
    assert_eq!(count(&out, "rgb(0,0,0)"), 0);
    assert_eq!(count(&out, "fill=\"#112233\""), 4);
    assert_eq!(count(&out, "stroke=\"#112233\""), 1);
}

#[test]
fn white_becomes_the_theme_background() {
    let out = map_svg_colors(GUEST, "#112233", "#aabbcc");
    for spelling in ["white", "#fff", "#ffffff", "rgb(255,255,255)"] {
        assert!(!out.contains(spelling), "{spelling} was not substituted");
    }
    assert_eq!(count(&out, "fill=\"#aabbcc\""), 3);
    assert_eq!(count(&out, "stroke=\"#aabbcc\""), 1);
}

#[test]
fn gradient_stops_and_flood_colours_are_substituted() {
    let svg = "<svg><defs><linearGradient>\
<stop offset=\"0\" stop-color=\"#000\"/>\
<stop offset=\"1\" stop-color=\"white\"/>\
</linearGradient><filter><feFlood flood-color=\"black\"/></filter></defs></svg>";
    let out = map_svg_colors(svg, "#111111", "#eeeeee");
    assert!(out.contains("stop-color=\"#111111\""));
    assert!(out.contains("stop-color=\"#eeeeee\""));
    assert!(out.contains("flood-color=\"#111111\""));
}

#[test]
fn light_and_dark_themes_produce_different_formulas() {
    // The cache key includes fg/bg, so a Light -> Dark switch cannot reuse a
    // formula tinted with the old palette. The substitution itself is deterministic.
    let light = map_svg_colors(GUEST, "#1a1a1a", "#ffffff");
    let dark = map_svg_colors(GUEST, "#f2f2f2", "#000000");
    assert_ne!(light, dark);
    assert!(light.contains("fill=\"#1a1a1a\"") && light.contains("fill=\"#ffffff\""));
    assert!(dark.contains("fill=\"#f2f2f2\"") && dark.contains("fill=\"#000000\""));
}

#[test]
fn white_foreground_is_not_rewritten_by_the_background_pass() {
    // Regression: fg == "#ffffff" used to be turned back into bg because the
    // white->bg pass ran after black->fg and matched the freshly inserted value.
    let svg = "<svg><text stroke=\"currentColor\" fill=\"black\">x</text></svg>";
    let out = map_svg_colors(svg, "#ffffff", "#101010");
    assert_eq!(count(&out, "stroke=\"#ffffff\""), 1);
    assert_eq!(count(&out, "fill=\"#ffffff\""), 1);
    assert!(!out.contains("#101010"));
}

#[test]
fn substitution_is_textual_and_deliberately_narrow() {
    // What is NOT covered, pinned down so the limitation is honest and cannot
    // silently regress into a false claim of full CSS/SVG colour support.
    let svg = "<svg><text style=\"fill:#000;stroke:#fff\" fill='#123456' \
fill=\"rgb(0, 0, 0)\" fill=black flood-color=\"red\">x</text></svg>";
    let out = map_svg_colors(svg, "#111111", "#eeeeee");
    assert!(
        out.contains("style=\"fill:#000;stroke:#fff\""),
        "CSS style is not parsed"
    );
    assert!(
        out.contains("fill='#123456'"),
        "arbitrary hex is not a black/white spelling"
    );
    assert!(
        out.contains("fill=\"rgb(0, 0, 0)\""),
        "spaced rgb() is not matched"
    );
    assert!(
        out.contains("fill=black"),
        "unquoted attribute values are not matched"
    );
    assert!(
        out.contains("flood-color=\"red\""),
        "named colours other than black/white survive"
    );
}

#[test]
fn fit_svg_keeps_a_nonzero_baseline_and_caps_the_width() {
    // metrics: width 100, height 40, font-size 20, baseline y = 28.
    let (narrow, baseline) = fit_svg(GUEST, 20.0, 50.0, None);
    assert!(baseline > 0.0, "the inline element has no baseline offset");
    assert!(
        narrow.contains("width=\"50.00\""),
        "the formula was not capped: {narrow}"
    );
    assert!(
        narrow.contains("height=\"20.00\""),
        "height should scale with width"
    );

    // When the column is wide, target_font governs and the baseline is still
    // non-zero (proportional to the SVG's own `<text y>`).
    let (wide, baseline) = fit_svg(GUEST, 20.0, 1000.0, None);
    assert!(
        (baseline - 28.0).abs() < 0.01,
        "unexpected baseline: {baseline}"
    );
    assert!(
        wide.contains("width=\"100\""),
        "a fitting formula keeps its intrinsic size"
    );
}

#[test]
fn inline_math_height_is_capped_but_display_math_is_not() {
    // The inline path passes max_height = size * 2.6; a tall fraction is scaled
    // down, and its baseline scales with it so it still sits on the text line.
    let (fitted, baseline) = fit_svg(GUEST, 20.0, 1000.0, Some(20.0));
    assert!(fitted.contains("height=\"20.00\""));
    assert!(
        (baseline - 14.0).abs() < 0.01,
        "baseline did not follow the scale: {baseline}"
    );
}

#[test]
fn unparseable_svg_is_left_untouched_with_a_zero_baseline() {
    let plain = "<svg><text>y</text></svg>";
    let (out, baseline) = fit_svg(plain, 20.0, 100.0, None);
    assert_eq!(out, plain);
    assert_eq!(baseline, 0.0);
}

#[test]
fn fit_svg_rewrites_only_the_root_svg_attributes() {
    // Nested `width`/`height` belong to the drawing, not to the formula box:
    // a root-only rewrite must leave the `<rect>` and `<g>` untouched.
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"40\">\
<rect x=\"0\" y=\"0\" width=\"100\" height=\"40\"/>\
<text font-size=\"20\" y=\"28\" fill=\"currentColor\">a</text>\
<g width=\"10\" height=\"5\"><rect width=\"7\" height=\"3\"/></g></svg>";
    let (out, baseline) = fit_svg(svg, 20.0, 50.0, None);
    assert!(baseline > 0.0, "{out}");
    assert!(out.contains("width=\"50.00\""), "{out}");
    assert!(
        out.contains("<rect x=\"0\" y=\"0\" width=\"100\" height=\"40\"/>"),
        "{out}"
    );
    assert!(out.contains("<g width=\"10\" height=\"5\">"), "{out}");
    assert!(out.contains("<rect width=\"7\" height=\"3\"/>"), "{out}");
}

#[test]
fn path_only_svg_scales_via_data_attributes() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"40\" data-font-size=\"20\" data-baseline=\"30\">\
<path d=\"M0 0 L10 10\" fill=\"currentColor\"/></svg>";
    let (out, baseline) = fit_svg(svg, 40.0, 400.0, None);
    assert!(
        (baseline - 60.0).abs() < 0.01,
        "expected 60.0, got {baseline}"
    );
    assert!(out.contains("width=\"200.00\""), "{out}");
    assert!(out.contains("height=\"80.00\""), "{out}");
}
