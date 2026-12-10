//! Directory-based themes.
//!
//! A theme is a folder under `~/.config/mdpad/themes/` with two files:
//!
//! ```text
//! themes/tuff/
//! ├── colors.toml   # [light], [dark], optional [styles.*]
//! └── layout.toml   # [meta], [ui], [preview], [layout], [[node]]...
//! ```
//!
//! The active theme is a pointer file `~/.config/mdpad/theme` containing the
//! folder name. Adding a folder makes it show up in Settings automatically.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{LayoutConfig, PreviewConfig, UiConfig};
use crate::layout_spec::Style;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiOverride {
    pub font_family: Option<String>,
    pub mono_font_family: Option<String>,
    pub font_size: Option<f32>,
    pub small_size: Option<f32>,
    pub mono_font_size: Option<f32>,
    pub radius: Option<f32>,
    pub toolbar_height: Option<f32>,
    pub status_height: Option<f32>,
    pub panel_padding: Option<f32>,
    pub transition_ms: Option<f32>,
    pub glyph_icons: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutOverride {
    pub sidebar_width: Option<f32>,
    pub sidebar_side: Option<String>,
    pub toolbar_position: Option<String>,
    pub toolbar_in_editor: Option<bool>,
    pub status_position: Option<String>,
    pub split_ratio: Option<f32>,
    pub preview_max_width: Option<f32>,
    pub content_align: Option<String>,
    pub editor_padding: Option<f32>,
    pub window_width: Option<f32>,
    pub window_height: Option<f32>,
    pub window_mode: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TomlNode {
    pub id: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub style: Style,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub src: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ThemeLayout {
    pub meta: Meta,
    pub ui: Option<UiOverride>,
    pub preview: Option<PreviewConfig>,
    pub layout: Option<LayoutOverride>,
    #[serde(default)]
    pub node: Vec<TomlNode>,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: Option<String>,
    pub dir: PathBuf,
    pub layout: ThemeLayout,
    pub has_colors: bool,
}

impl Theme {
    pub fn colors_path(&self) -> PathBuf {
        self.dir.join("colors.toml")
    }

    pub fn layout_path(&self) -> PathBuf {
        self.dir.join("layout.toml")
    }
}

pub fn themes_dir() -> PathBuf {
    crate::config::config_dir().join("themes")
}

pub fn active_pointer_path() -> PathBuf {
    crate::config::config_dir().join("theme")
}

pub fn active_id() -> Option<String> {
    let raw = fs::read_to_string(active_pointer_path()).ok()?;
    let id = raw.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_owned())
    }
}

pub fn set_active(id: Option<&str>) -> io::Result<()> {
    let path = active_pointer_path();
    match id {
        Some(id) => {
            fs::create_dir_all(crate::config::config_dir())?;
            crate::fsx::write_atomic(&path, id)
        }
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
    }
}

fn read_layout(dir: &Path) -> ThemeLayout {
    fs::read_to_string(dir.join("layout.toml"))
        .ok()
        .and_then(|raw| toml::from_str(&raw).ok())
        .unwrap_or_default()
}

fn theme_name(dir: &Path, meta: &Meta) -> String {
    meta.name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "theme".to_owned())
        })
}

/// Every theme folder with a `colors.toml` or `layout.toml`, sorted by name.
pub fn scan() -> Vec<Theme> {
    let root = themes_dir();
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut themes: Vec<Theme> = entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            if !dir.is_dir() {
                return None;
            }
            let has_colors = dir.join("colors.toml").exists();
            let has_layout = dir.join("layout.toml").exists();
            if !has_colors && !has_layout {
                return None;
            }
            let layout = read_layout(&dir);
            let id = dir.file_name()?.to_string_lossy().into_owned();
            Some(Theme {
                name: theme_name(&dir, &layout.meta),
                description: layout
                    .meta
                    .description
                    .clone()
                    .unwrap_or_else(|| format!("Тема {id}")),
                author: layout.meta.author.clone(),
                id,
                dir,
                layout,
                has_colors,
            })
        })
        .collect();
    themes.sort_by_key(|a| a.name.to_lowercase());
    themes
}

pub fn find(id: &str) -> Option<Theme> {
    scan().into_iter().find(|theme| theme.id == id)
}

pub fn active() -> Option<Theme> {
    let id = active_id()?;
    find(&id)
}

/// Create the themes directory, migrate legacy preset installs and make sure
/// the bundled Tuff example is always present.
pub fn ensure_setup() {
    let _ = fs::create_dir_all(themes_dir());
    if active_id().is_none() {
        let stamp = fs::read_to_string(crate::preset::stamp_path()).unwrap_or_default();
        match stamp.trim() {
            "tuff" => {
                let _ = crate::preset::install_tuff();
            }
            "hud" => {
                let _ = crate::preset::install_hud();
            }
            _ => {}
        }
    }
    if !themes_dir().join("tuff").exists() {
        let _ = crate::preset::seed_tuff();
    }
    if !themes_dir().join("hud").exists() {
        let _ = crate::preset::seed_hud();
    }
}

impl UiOverride {
    pub fn apply(&self, ui: &mut UiConfig) {
        if let Some(value) = &self.font_family {
            ui.font_family = value.clone();
        }
        if let Some(value) = &self.mono_font_family {
            ui.mono_font_family = value.clone();
        }
        if let Some(value) = self.font_size {
            ui.font_size = value;
        }
        if let Some(value) = self.small_size {
            ui.small_size = value;
        }
        if let Some(value) = self.mono_font_size {
            ui.mono_font_size = value;
        }
        if let Some(value) = self.radius {
            ui.radius = value;
        }
        if let Some(value) = self.toolbar_height {
            ui.toolbar_height = value;
        }
        if let Some(value) = self.status_height {
            ui.status_height = value;
        }
        if let Some(value) = self.panel_padding {
            ui.panel_padding = value;
        }
        if let Some(value) = self.transition_ms {
            ui.transition_ms = value;
        }
        if let Some(value) = self.glyph_icons {
            ui.glyph_icons = value;
        }
    }

    /// True when no field is set.
    pub fn is_empty(&self) -> bool {
        self.font_family.is_none()
            && self.mono_font_family.is_none()
            && self.font_size.is_none()
            && self.small_size.is_none()
            && self.mono_font_size.is_none()
            && self.radius.is_none()
            && self.toolbar_height.is_none()
            && self.status_height.is_none()
            && self.panel_padding.is_none()
            && self.transition_ms.is_none()
            && self.glyph_icons.is_none()
    }

    /// Pin every field the user changed between `old` and `new`, copying it
    /// into `target` (the user's own config).
    pub fn pin_diff(&mut self, target: &mut UiConfig, old: &UiConfig, new: &UiConfig) {
        if old.font_family != new.font_family {
            self.font_family = Some(new.font_family.clone());
            target.font_family = new.font_family.clone();
        }
        if old.mono_font_family != new.mono_font_family {
            self.mono_font_family = Some(new.mono_font_family.clone());
            target.mono_font_family = new.mono_font_family.clone();
        }
        if old.font_size != new.font_size {
            self.font_size = Some(new.font_size);
            target.font_size = new.font_size;
        }
        if old.small_size != new.small_size {
            self.small_size = Some(new.small_size);
            target.small_size = new.small_size;
        }
        if old.mono_font_size != new.mono_font_size {
            self.mono_font_size = Some(new.mono_font_size);
            target.mono_font_size = new.mono_font_size;
        }
        if old.radius != new.radius {
            self.radius = Some(new.radius);
            target.radius = new.radius;
        }
        if old.toolbar_height != new.toolbar_height {
            self.toolbar_height = Some(new.toolbar_height);
            target.toolbar_height = new.toolbar_height;
        }
        if old.status_height != new.status_height {
            self.status_height = Some(new.status_height);
            target.status_height = new.status_height;
        }
        if old.panel_padding != new.panel_padding {
            self.panel_padding = Some(new.panel_padding);
            target.panel_padding = new.panel_padding;
        }
        if old.transition_ms != new.transition_ms {
            self.transition_ms = Some(new.transition_ms);
            target.transition_ms = new.transition_ms;
        }
        if old.glyph_icons != new.glyph_icons {
            self.glyph_icons = Some(new.glyph_icons);
            target.glyph_icons = new.glyph_icons;
        }
    }
}

impl LayoutOverride {
    pub fn apply(&self, layout: &mut LayoutConfig) {
        if let Some(value) = self.sidebar_width {
            layout.sidebar_width = value;
        }
        if let Some(value) = &self.sidebar_side {
            layout.sidebar_side = value.clone();
        }
        if let Some(value) = &self.toolbar_position {
            layout.toolbar_position = value.clone();
        }
        if let Some(value) = self.toolbar_in_editor {
            layout.toolbar_in_editor = value;
        }
        if let Some(value) = &self.status_position {
            layout.status_position = value.clone();
        }
        if let Some(value) = self.split_ratio {
            layout.split_ratio = value;
        }
        if let Some(value) = self.preview_max_width {
            layout.preview_max_width = value;
        }
        if let Some(value) = &self.content_align {
            layout.content_align = value.clone();
        }
        if let Some(value) = self.editor_padding {
            layout.editor_padding = value;
        }
        if let Some(value) = self.window_width {
            layout.window_width = value;
        }
        if let Some(value) = self.window_height {
            layout.window_height = value;
        }
        if let Some(value) = &self.window_mode {
            layout.window_mode = value.clone();
        }
    }

    /// True when no field is set.
    pub fn is_empty(&self) -> bool {
        self.sidebar_width.is_none()
            && self.sidebar_side.is_none()
            && self.toolbar_position.is_none()
            && self.toolbar_in_editor.is_none()
            && self.status_position.is_none()
            && self.split_ratio.is_none()
            && self.preview_max_width.is_none()
            && self.content_align.is_none()
            && self.editor_padding.is_none()
            && self.window_width.is_none()
            && self.window_height.is_none()
            && self.window_mode.is_none()
    }

    /// Pin every field the user changed between `old` and `new`, copying it
    /// into `target` (the user's own config).
    pub fn pin_diff(&mut self, target: &mut LayoutConfig, old: &LayoutConfig, new: &LayoutConfig) {
        if old.sidebar_width != new.sidebar_width {
            self.sidebar_width = Some(new.sidebar_width);
            target.sidebar_width = new.sidebar_width;
        }
        if old.sidebar_side != new.sidebar_side {
            self.sidebar_side = Some(new.sidebar_side.clone());
            target.sidebar_side = new.sidebar_side.clone();
        }
        if old.toolbar_position != new.toolbar_position {
            self.toolbar_position = Some(new.toolbar_position.clone());
            target.toolbar_position = new.toolbar_position.clone();
        }
        if old.toolbar_in_editor != new.toolbar_in_editor {
            self.toolbar_in_editor = Some(new.toolbar_in_editor);
            target.toolbar_in_editor = new.toolbar_in_editor;
        }
        if old.status_position != new.status_position {
            self.status_position = Some(new.status_position.clone());
            target.status_position = new.status_position.clone();
        }
        if old.split_ratio != new.split_ratio {
            self.split_ratio = Some(new.split_ratio);
            target.split_ratio = new.split_ratio;
        }
        if old.preview_max_width != new.preview_max_width {
            self.preview_max_width = Some(new.preview_max_width);
            target.preview_max_width = new.preview_max_width;
        }
        if old.content_align != new.content_align {
            self.content_align = Some(new.content_align.clone());
            target.content_align = new.content_align.clone();
        }
        if old.editor_padding != new.editor_padding {
            self.editor_padding = Some(new.editor_padding);
            target.editor_padding = new.editor_padding;
        }
        if old.window_width != new.window_width {
            self.window_width = Some(new.window_width);
            target.window_width = new.window_width;
        }
        if old.window_height != new.window_height {
            self.window_height = Some(new.window_height);
            target.window_height = new.window_height;
        }
        if old.window_mode != new.window_mode {
            self.window_mode = Some(new.window_mode.clone());
            target.window_mode = new.window_mode.clone();
        }
    }
}

impl ThemeLayout {
    pub fn apply_config(&self, config: &mut crate::config::Config) {
        if let Some(ui) = &self.ui {
            ui.apply(&mut config.ui);
        }
        if let Some(preview) = &self.preview {
            preview.apply_to(&mut config.preview);
        }
        if let Some(layout) = &self.layout {
            layout.apply(&mut config.layout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_tuff_layout_parses() {
        let layout: ThemeLayout = toml::from_str(crate::preset::TUFF_LAYOUT)
            .unwrap_or_else(|error| panic!("tuff layout: {error}"));
        assert!(layout.ui.is_some());
        assert_eq!(layout.ui.as_ref().unwrap().radius, Some(0.0));
        assert!(!layout.node.is_empty());
    }

    /// VIS-04: the Tuff preset carries the marked, un-scaled heading look, and
    /// every one of those keys has to survive the parse and the merge into the
    /// live config — otherwise the theme silently falls back to the Standard
    /// typography.
    #[test]
    fn tuff_preview_options_reach_the_config() {
        let layout: ThemeLayout = toml::from_str(crate::preset::TUFF_LAYOUT).unwrap();
        let mut config = crate::config::Config::default();
        assert!(!config.preview.heading_marks.unwrap_or(false));
        layout.apply_config(&mut config);
        assert_eq!(config.preview.heading_scale, Some(1.0));
        assert_eq!(config.preview.heading_marks, Some(true));
        assert_eq!(config.preview.heading_rules, Some(true));
        assert_eq!(config.preview.mono_task_markers, Some(true));
        assert_eq!(config.preview.mono_code_blocks, Some(true));
        assert_eq!(config.preview.mono_inline_code, Some(true));
    }
}
