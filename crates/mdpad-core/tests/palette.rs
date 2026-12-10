//! The extra palette tokens: what an old `theme.toml` resolves to, and what a
//! full one can set.
//!
//! Outside `src/` on purpose: a `#[test]` inside the kernel
//! crate makes rustc expand attribute macros for minutes. These need the GPUI
//! palette types, so they live here even though no window is involved.

use gpui_kit::component::theme::ThemeColor;
use gpui_kit::rgba;

use mdpad_core::theme::{apply_palette, PaletteOverride, ThemeOverrides, Tokens};

/// A `theme.toml` written before the extra tokens existed: exactly the twelve
/// keys the template had.
const OLD_THEME: &str = r##"
[light]
background = "#f7f6f3"
foreground = "#1c1a17"
border = "#e3dfd7"
muted = "#eeece6"
muted_foreground = "#6f6a62"
primary = "#b0502a"
primary_foreground = "#fffdf8"
primary_hover = "#c05c33"
secondary = "#efece5"
accent = "#f0e6df"
selection = "#f0d9c9"
caret = "#b0502a"

[dark]
background = "#141413"
foreground = "#f2efe9"
border = "#2c2b28"
muted = "#24231f"
muted_foreground = "#9a948b"
primary = "#e08a5c"
primary_foreground = "#1a1a18"
primary_hover = "#e89a72"
secondary = "#22221f"
accent = "#2a2723"
selection = "#4a3527"
caret = "#e08a5c"
"##;

fn resolved(theme: &str, dark: bool) -> (ThemeColor, Tokens) {
    let overrides: ThemeOverrides = toml::from_str(theme).expect("theme parses");
    let palette: &PaletteOverride = if dark {
        &overrides.dark
    } else {
        &overrides.light
    };
    let mut colors = if dark {
        *ThemeColor::dark()
    } else {
        *ThemeColor::light()
    };
    apply_palette(&mut colors, palette, dark);
    let tokens = Tokens::resolve(&colors, palette);
    (colors, tokens)
}

#[test]
fn an_old_theme_file_gets_the_documented_fallbacks() {
    for dark in [false, true] {
        let (colors, tokens) = resolved(OLD_THEME, dark);

        // Derived from the palette the file actually set, not from the engine
        // defaults: an old file that recolours `muted`/`border` still paints
        // code and quotes in *its* colours.
        assert_eq!(tokens.select_bg, colors.selection);
        assert_eq!(tokens.select_fg, colors.foreground);
        assert_eq!(tokens.code_bg, colors.muted);
        assert_eq!(tokens.quote_bar, colors.border);
        assert_eq!(tokens.hr, colors.border);

        // Roles the engine owns and the file never set: unchanged.
        let engine = if dark {
            *ThemeColor::dark()
        } else {
            *ThemeColor::light()
        };
        assert_eq!(tokens.error, engine.danger);
        assert_eq!(tokens.warn, engine.warning);
        assert_eq!(tokens.link, engine.link);
        assert_eq!(tokens.table_head, engine.table_head);
    }
}

#[test]
fn the_new_tokens_override_the_fallbacks() {
    let theme = r##"
[light]
foreground = "#1c1a17"
border = "#e3dfd7"
muted = "#eeece6"
selection = "#f0d9c9"
select_fg = "#ffffff"
error = "#cc0000"
warn = "#cc8800"
link = "#0055cc"
code_bg = "#101010"
quote_bar = "#202020"
hr = "#303030"
table_head = "#404040"
"##;
    let (colors, tokens) = resolved(theme, false);

    assert_eq!(tokens.select_fg, rgba(0xffffffff).into());
    assert_eq!(tokens.error, rgba(0xcc0000ff).into());
    assert_eq!(tokens.warn, rgba(0xcc8800ff).into());
    assert_eq!(tokens.link, rgba(0x0055ccff).into());
    assert_eq!(tokens.code_bg, rgba(0x101010ff).into());
    assert_eq!(tokens.quote_bar, rgba(0x202020ff).into());
    assert_eq!(tokens.hr, rgba(0x303030ff).into());
    assert_eq!(tokens.table_head, rgba(0x404040ff).into());
    // `selection` is still the selection background; there is no second knob.
    assert_eq!(tokens.select_bg, colors.selection);
}

#[test]
fn an_unparsable_colour_falls_back_instead_of_failing() {
    let theme = r##"
[light]
background = "#f7f6f3"
code_bg = "not-a-colour"
link = "#12"
"##;
    let (colors, tokens) = resolved(theme, false);
    assert_eq!(tokens.code_bg, colors.muted);
    assert_eq!(tokens.link, ThemeColor::light().link);
}

/// The set of tokens a file can set is the audit's list; a key that is not in
/// [`PaletteOverride`] would be ignored silently, so name them here.
#[test]
fn every_documented_token_is_a_field() {
    let full = PaletteOverride {
        select_fg: Some("#ffffff".into()),
        error: Some("#ffffff".into()),
        warn: Some("#ffffff".into()),
        link: Some("#ffffff".into()),
        code_bg: Some("#ffffff".into()),
        quote_bar: Some("#ffffff".into()),
        hr: Some("#ffffff".into()),
        table_head: Some("#ffffff".into()),
        ..PaletteOverride::default()
    };
    let from_toml: PaletteOverride = toml::from_str(
        "select_fg = \"#ffffff\"\nerror = \"#ffffff\"\nwarn = \"#ffffff\"\n\
         link = \"#ffffff\"\ncode_bg = \"#ffffff\"\nquote_bar = \"#ffffff\"\n\
         hr = \"#ffffff\"\ntable_head = \"#ffffff\"\n",
    )
    .expect("all token keys parse");
    assert_eq!(from_toml, full);
}
