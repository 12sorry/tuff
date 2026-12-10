//! Structural guards for the text-icon optical corrections.
//!
//! These are constants, not pixels: `NoopTextSystem` has no glyph advances, so
//! a headless test cannot see the corrected ink. What it *can* lock is that the
//! corrections stay bounded and that the three toolbar marks D3 called out are
//! actually corrected — and that `glyph()` keeps its pinned slot, checked by
//! `ui_smoke.rs` (`glyph_icons_replace_the_toolbar_and_mode_svgs`).

use mdpad_core::icons::{self, GlyphOptics, Icon};

#[test]
fn every_correction_stays_within_the_pinned_slot_budget() {
    for icon in Icon::ALL {
        let o = icons::glyph_optics(icon);
        assert!(
            o.scale > 0.0 && o.scale <= GlyphOptics::MAX_SCALE,
            "{:?} has scale {} outside (0, {}]",
            icon,
            o.scale,
            GlyphOptics::MAX_SCALE
        );
        assert!(
            o.dy.abs() <= GlyphOptics::MAX_DY,
            "{:?} has dy {} outside +/-{}",
            icon,
            o.dy,
            GlyphOptics::MAX_DY
        );
    }
}

#[test]
fn the_three_small_toolbar_marks_are_corrected() {
    let code = icons::glyph_optics(Icon::Code);
    assert!(
        code.scale > 1.5 && code.dy >= 8.0,
        "the backtick must be enlarged and dropped toward the optical centre: {code:?}"
    );

    let list = icons::glyph_optics(Icon::List);
    assert!(list.scale > 1.8, "the bullet must be enlarged: {list:?}");

    let rule = icons::glyph_optics(Icon::Rule);
    assert!(
        rule.bold && rule.scale > 1.0 && rule.scale <= 1.5,
        "the em dash must be thickened, not widened into the next button: {rule:?}"
    );

    let settings = icons::glyph_optics(Icon::Settings);
    assert!(
        settings.scale > 1.0,
        "the settings dial must be enlarged: {settings:?}"
    );
}

#[test]
fn uncorrected_icons_are_untouched() {
    for icon in [
        Icon::Bold,
        Icon::Italic,
        Icon::Heading,
        Icon::Link,
        Icon::Quote,
        Icon::CodeBlock,
        Icon::Edit,
        Icon::Split,
        Icon::Preview,
        Icon::Panel,
        Icon::Refresh,
        Icon::Add,
        Icon::Remove,
        Icon::Folder,
        Icon::FolderAdd,
        Icon::FolderOpen,
        Icon::Note,
        Icon::CheckBox,
        Icon::CheckBoxBlank,
        Icon::ChevronRight,
        Icon::ChevronDown,
    ] {
        assert_eq!(
            icons::glyph_optics(icon),
            GlyphOptics::NEUTRAL,
            "{icon:?} changed without an optical reason"
        );
    }
}
