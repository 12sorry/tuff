//! Built-in interface presets.
//!
//! The HUD demo is compiled into the binary: its layout and procedural art
//! are written to the config directory on demand, so the settings window can
//! switch presets without shipping loose files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::config_dir;

const HUD_LAYOUT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/hud/layout.json"
));

const HUD_THEME: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/hud/theme.toml"
));

pub const TUFF_COLORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/tuff/colors.toml"
));

pub const TUFF_LAYOUT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/tuff/layout.toml"
));

const HUD_ASSETS: &[(&str, &[u8])] = &[
    (
        "bg.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/bg.png"
        )),
    ),
    (
        "orb_blue.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/orb_blue.png"
        )),
    ),
    (
        "orb_red.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/orb_red.png"
        )),
    ),
    (
        "orb_violet.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/orb_violet.png"
        )),
    ),
    (
        "chart_ring.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/chart_ring.png"
        )),
    ),
    (
        "chart_line.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/chart_line.png"
        )),
    ),
    (
        "chart_wave.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/chart_wave.png"
        )),
    ),
    (
        "chart_bars.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/chart_bars.png"
        )),
    ),
    (
        "land.png",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/hud/assets/land.png"
        )),
    ),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    /// The built-in layout derived from `[layout]`.
    Standard,
    /// The HUD demo from `examples/hud`.
    Hud,
    /// The mono/tuff theme from `examples/tuff`.
    Tuff,
    /// A user-owned `layout.json`.
    Custom,
}

impl Preset {
    pub fn title(self) -> &'static str {
        match self {
            Preset::Standard => "Стандартная",
            Preset::Hud => "HUD Observatory",
            Preset::Tuff => "Tuff Mono",
            Preset::Custom => "Своя раскладка",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Preset::Standard => "Встроенный каркас: тулбар, область и статус.",
            Preset::Hud => "Космический фон, стойки, нижний ряд, свечение и графики.",
            Preset::Tuff => "Монохром, один шрифт, без радиусов, оранжевый курсор.",
            Preset::Custom => "Ваш собственный layout.json.",
        }
    }
}

pub fn layout_path() -> PathBuf {
    config_dir().join("layout.json")
}

pub fn demo_layout_path() -> PathBuf {
    config_dir().join("layout.hud.json")
}

pub fn stamp_path() -> PathBuf {
    config_dir().join("preset")
}

pub fn tuff_theme_path() -> PathBuf {
    config_dir().join("theme.tuff.toml")
}

/// Which preset is active right now (legacy helper used by tests and by
/// the pre-themes-folder fallback in `theme.rs`).
pub fn active() -> Preset {
    if let Some(id) = crate::themes::active_id() {
        return match id.as_str() {
            "hud" => Preset::Hud,
            "tuff" => Preset::Tuff,
            _ => Preset::Custom,
        };
    }
    let stamp = fs::read_to_string(stamp_path()).unwrap_or_default();
    match stamp.trim() {
        "hud" => return Preset::Hud,
        "tuff" => return Preset::Tuff,
        _ => {}
    }
    if let Ok(active) = fs::read_to_string(layout_path()) {
        if active.trim() == HUD_LAYOUT.trim() {
            return Preset::Hud;
        }
        return Preset::Custom;
    }
    Preset::Standard
}

fn backup_active(dir: &Path) -> io::Result<()> {
    let active = dir.join("layout.json");
    if active.exists() {
        fs::copy(&active, dir.join("layout.json.bak"))?;
    }
    Ok(())
}

fn toml_string(value: &str) -> String {
    format!("{value:?}")
}

fn write_theme_node(
    node: &crate::layout_spec::Node,
    id: &str,
    parent: Option<&str>,
    out: &mut String,
    counter: &mut usize,
) {
    out.push_str("\n[[node]]\n");
    out.push_str(&format!("id = {}\n", toml_string(id)));
    if let Some(parent) = parent {
        out.push_str(&format!("parent = {}\n", toml_string(parent)));
    }
    out.push_str(&format!("type = {}\n", toml_string(&node.kind)));
    if let Some(slot) = &node.slot {
        out.push_str(&format!("slot = {}\n", toml_string(slot)));
    }
    if let Some(text) = &node.text {
        out.push_str(&format!("text = {}\n", toml_string(text)));
    }
    if let Some(src) = &node.src {
        out.push_str(&format!(
            "src = {}\n",
            toml_string(&src.replace("hud/assets/", "assets/"))
        ));
    }
    let mut style = node.style.clone();
    if let Some(image) = style.image.take() {
        style.image = Some(image.replace("hud/assets/", "assets/"));
    }
    let style_toml = toml::to_string(&style).unwrap_or_default();
    if !style_toml.trim().is_empty() {
        out.push_str("\n[node.style]\n");
        out.push_str(&style_toml);
    }
    for child in &node.children {
        *counter += 1;
        let child_id = format!("n{counter}");
        write_theme_node(child, &child_id, Some(id), out, counter);
    }
}

fn hud_layout_toml() -> String {
    let Ok(root) = serde_json::from_str::<crate::layout_spec::Node>(HUD_LAYOUT) else {
        return String::new();
    };
    let mut out = String::from(
        "[meta]\nname = \"HUD Observatory\"\ndescription = \"Космический фон, стойки, нижний ряд, свечение и графики.\"\n\n",
    );
    let mut counter = 0usize;
    write_theme_node(&root, "root", None, &mut out, &mut counter);
    out
}

/// Write the bundled HUD layout and art into `themes/hud` without
/// activating it. Used for the first-run theme catalog.
pub fn seed_hud() -> io::Result<()> {
    let dir = crate::themes::themes_dir().join("hud");
    if dir.join("layout.toml").exists() && dir.join("colors.toml").exists() {
        return Ok(());
    }
    fs::create_dir_all(dir.join("assets"))?;
    for (name, bytes) in HUD_ASSETS {
        crate::fsx::write_atomic(&dir.join("assets").join(name), bytes)?;
    }
    crate::fsx::write_atomic(&dir.join("colors.toml"), HUD_THEME)?;
    crate::fsx::write_atomic(&dir.join("layout.toml"), hud_layout_toml())?;
    Ok(())
}

/// Write the bundled HUD layout and art into `themes/hud` and activate it.
pub fn install_hud() -> io::Result<PathBuf> {
    seed_hud()?;
    let dir = crate::themes::themes_dir().join("hud");
    backup_active(&config_dir())?;
    let _ = fs::remove_file(layout_path());
    crate::themes::set_active(Some("hud"))?;
    fs::write(stamp_path(), "hud")?;
    Ok(dir.join("layout.toml"))
}

/// Create `themes/tuff` from the bundled design, keeping a user-edited
/// `theme.tuff.toml` palette if it exists.
pub fn seed_tuff() -> io::Result<()> {
    let dir = crate::themes::themes_dir().join("tuff");
    fs::create_dir_all(&dir)?;
    if !dir.join("colors.toml").exists() {
        let colors = fs::read_to_string(tuff_theme_path())
            .ok()
            .filter(|raw| !raw.trim().is_empty())
            .unwrap_or_else(|| TUFF_COLORS.to_owned());
        crate::fsx::write_atomic(&dir.join("colors.toml"), colors)?;
    }
    if !dir.join("layout.toml").exists() {
        crate::fsx::write_atomic(&dir.join("layout.toml"), TUFF_LAYOUT)?;
    }
    Ok(())
}

pub fn install_tuff() -> io::Result<()> {
    seed_tuff()?;
    let _ = fs::remove_file(layout_path());
    crate::themes::set_active(Some("tuff"))?;
    fs::write(stamp_path(), "tuff")?;
    Ok(())
}

/// Back to the built-in/l egacy configuration (`theme.toml` + `layout.json`
/// if present, otherwise the default layout).
pub fn install_standard() -> io::Result<()> {
    crate::themes::set_active(None)?;
    let _ = fs::remove_file(stamp_path());
    Ok(())
}
