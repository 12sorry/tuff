//! The glyph set must be drawable by the font the app actually configures.
//!
//! `ui.glyph_icons` replaces an SVG with a single character in a pinned
//! `size`×`size` box. A codepoint outside the mono font's cmap does not fail
//! loudly: GPUI's shaper falls back to whatever face on the machine happens to
//! have it (different metrics, so the cell jumps) or draws tofu on a minimal
//! system. This test is the guard on both halves:
//!
//! 1. [`every_glyph_char_is_in_the_verified_set`] — static: `glyph_char` may only
//!    return a character from `icons::MONO_GLYPH_COVERAGE`.
//! 2. [`the_configured_mono_font_covers_the_verified_set`] — live: when
//!    fontconfig and the configured family are installed, the font itself is
//!    asked about every listed codepoint, so the constant cannot drift from the
//!    font it documents. It skips (and says so) when fontconfig is absent, which
//!    is what keeps a slim CI image green.
//!
//! It deliberately does not render: `NoopTextSystem` in `ui_smoke.rs` has no
//! glyphs, so "did the font draw it" can only be answered by the font.

use std::collections::HashSet;
use std::process::Command;

use mdpad_core::config::Config;
use mdpad_core::icons::{self, Icon};

/// `0041` for `A`, the form `fontconfig`'s `:charset=` pattern wants.
fn hex(ch: char) -> String {
    format!("{:04X}", ch as u32)
}

/// Every family fontconfig reports for faces that carry `ch`.
///
/// `None` means fontconfig itself is unavailable or failed, never "no match" —
/// that distinction is what lets the live test skip instead of lie.
fn families_covering(ch: char) -> Option<String> {
    let out = Command::new("fc-list")
        .arg("--format=%{family}\n")
        .arg(format!(":charset={}", hex(ch)))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `Some(true)`/`Some(false)` for a real answer, `None` when the question cannot
/// be asked (no fontconfig, or the family is not installed on this machine).
///
/// Family names are compared with spaces removed and case folded: `fc-list`
/// reports `JetBrainsMono NFM` for the Nerd Font builds of the same family.
fn family_covers(family: &str, ch: char) -> Option<bool> {
    let listed = families_covering(ch)?;
    let needle = family.to_lowercase().replace(' ', "");
    Some(
        listed
            .lines()
            .any(|line| line.to_lowercase().replace(' ', "").contains(&needle)),
    )
}

/// No `glyph_char` may name a codepoint the mono font cannot draw, and it must
/// stay one cell wide: the box is `size`×`size`, so a two-character string would
/// overflow it instead of centring.
#[test]
fn every_glyph_char_is_in_the_verified_set() {
    assert_eq!(
        Icon::ALL.len(),
        25,
        "add the new variant to `Icon::ALL` (icons.rs) and to \
         `MONO_GLYPH_COVERAGE` if it needs a new character — this test walks that list"
    );

    for icon in Icon::ALL {
        let glyph = icons::glyph_char(icon);
        let mut chars = glyph.chars();
        let ch = chars
            .next()
            .unwrap_or_else(|| panic!("`{}` has an empty glyph", icon.name()));
        assert!(
            chars.next().is_none(),
            "`{}` uses {glyph:?}: the glyph box is one cell wide, so it must be one character",
            icon.name()
        );
        assert!(
            icons::MONO_GLYPH_COVERAGE.contains(&ch),
            "`{}` uses U+{} {ch:?}, which the mono font does not cover. \
             Pick a character from `icons::MONO_GLYPH_COVERAGE` and verify it with \
             `fc-list ':charset={}' family | grep -ci jetbrains` before adding it.",
            icon.name(),
            hex(ch),
            hex(ch)
        );
    }
}

/// Icons whose whole point is to be told apart must not share a glyph — that is
/// how a "collapsed into one character" refactor would slip through otherwise.
#[test]
fn distinct_actions_keep_distinct_glyphs() {
    let panes = [
        Icon::Panel,
        Icon::Split,
        Icon::Preview,
        Icon::FolderAdd,
        Icon::CheckBox,
        Icon::CheckBoxBlank,
        Icon::Add,
        Icon::Remove,
        Icon::Refresh,
        Icon::Settings,
    ];
    let unique: HashSet<&str> = panes.iter().map(|&icon| icons::glyph_char(icon)).collect();
    assert_eq!(
        unique.len(),
        panes.len(),
        "two of {panes:?} share a glyph: {:?}",
        panes
            .iter()
            .map(|&icon| (icon.name(), icons::glyph_char(icon)))
            .collect::<Vec<_>>()
    );
}

/// The live half: ask the font the app would use.
///
/// Skipped, with a note, when `fc-list` is missing or the family is not
/// installed — a machine without JetBrains Mono cannot answer the question, and
/// failing there would blame the glyph set for a missing package.
#[test]
fn the_configured_mono_font_covers_the_verified_set() {
    let family = Config::default().ui.mono_font_family;
    match family_covers(&family, 'A') {
        Some(true) => {}
        Some(false) => {
            eprintln!("skipping: {family:?} is not installed here (no face for 'A')");
            return;
        }
        None => {
            eprintln!("skipping: fontconfig (`fc-list`) is not available");
            return;
        }
    }

    let missing: Vec<String> = icons::MONO_GLYPH_COVERAGE
        .iter()
        .filter(|&&ch| family_covers(&family, ch) != Some(true))
        .map(|&ch| format!("U+{} {ch}", hex(ch)))
        .collect();
    assert!(
        missing.is_empty(),
        "{family:?} has no face covering {missing:?}. Replace those glyphs in \
         `icons::MONO_GLYPH_COVERAGE`/`glyph_char` with characters the font has \
         (`fc-list ':charset=<HEX>' family | grep -ci jetbrains` must be non-zero), \
         or re-verify the whole table for the new `mono_font_family` default."
    );
}
