use std::fs;

use mdpad_core::preset::{self, Preset};

#[test]
fn themes_install_switch_and_discover() {
    let root = std::env::temp_dir().join(format!("mdpad-themes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    std::env::set_var("XDG_CONFIG_HOME", &root);

    // Bundled HUD becomes a normal theme folder.
    let active = preset::install_hud().expect("install hud");
    assert!(active.ends_with("themes/hud/layout.toml"));
    assert_eq!(preset::active(), Preset::Hud);
    assert!(root.join("mdpad/themes/hud/colors.toml").exists());
    assert!(root.join("mdpad/themes/hud/layout.toml").exists());
    assert!(root.join("mdpad/themes/hud/assets/bg.png").exists());
    let hud_layout = fs::read_to_string(root.join("mdpad/themes/hud/layout.toml")).unwrap();
    assert!(hud_layout.contains("[[node]]"));
    // The bundled palette is compiled from `examples/hud/theme.toml`, not a
    // stale copy: the readable light `foreground` from the D1 fix ships too.
    let installed = fs::read_to_string(root.join("mdpad/themes/hud/colors.toml")).unwrap();
    assert_eq!(
        installed,
        include_str!("../../../examples/hud/theme.toml"),
        "the preset must ship the file it embeds"
    );
    assert!(installed.contains("foreground = \"#d7ecf7\""));
    let hud_theme = mdpad_core::theme::load_overrides();
    assert_eq!(hud_theme.dark.primary.as_deref(), Some("#5fd0ff"));
    assert_eq!(hud_theme.light.foreground.as_deref(), Some("#d7ecf7"));

    preset::install_standard().expect("install standard");
    assert_eq!(preset::active(), Preset::Standard);
    assert!(!root.join("mdpad/theme").exists());

    // Tuff is a folder with colors.toml + layout.toml.
    preset::install_tuff().expect("install tuff");
    assert_eq!(preset::active(), Preset::Tuff);
    assert!(root.join("mdpad/themes/tuff/colors.toml").exists());
    assert!(root.join("mdpad/themes/tuff/layout.toml").exists());
    assert!(!root.join("mdpad/layout.json").exists());

    let config = mdpad_core::config::Config::load();
    assert_eq!(config.ui.font_family, "JetBrains Mono");
    assert_eq!(config.ui.radius, 0.0);
    assert_eq!(config.ui.mono_font_size, 14.0);
    assert!(config.ui.glyph_icons);

    let theme = mdpad_core::theme::load_overrides();
    assert_eq!(theme.dark.primary.as_deref(), Some("#c9cbc4"));
    assert_eq!(theme.light.caret.as_deref(), Some("#a34a1a"));

    // A user folder appears in scan() without any registration.
    let custom = root.join("mdpad/themes/my-theme");
    fs::create_dir_all(&custom).unwrap();
    fs::write(
        custom.join("colors.toml"),
        "[dark]\nprimary = \"#ff0000\"\n",
    )
    .unwrap();
    mdpad_core::themes::set_active(Some("my-theme")).unwrap();
    let found = mdpad_core::themes::scan();
    assert!(found.iter().any(|theme| theme.id == "my-theme"));
    assert_eq!(mdpad_core::themes::active().unwrap().name, "my-theme");

    preset::install_standard().expect("standard again");
    assert_eq!(preset::active(), Preset::Standard);
    let config = mdpad_core::config::Config::load();
    assert_eq!(config.ui.font_family, "Noto Sans");

    let _ = fs::remove_dir_all(&root);
}
