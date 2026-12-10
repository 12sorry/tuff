//! The files a running window re-reads from disk.
//!
//! `config.toml`, the active theme's colours, `layout.json` and `icons/*.svg`
//! are re-read about once per second. Both reload paths (`reload_config` and
//! `reload_layout`) used to spell that out separately, and both hid the same
//! ordering rule: the user's `[styles.*]` are snapshotted before the theme
//! layers its own colours on top. `Config::save` writes that snapshot back, so
//! skipping it would persist the theme's colours into the user's file and make
//! switching presets irreversible.
//!
//! This module owns the four derived values plus the newest watched mtime that
//! says they are stale. `MdPad` keeps `config` itself, the module registry, the
//! theme `apply` call and the draft write.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use crate::config::{Config, Styles};
use crate::layout_spec::{self, Node};
use crate::theme::{self, ThemeOverrides};

/// Everything read from config/theme files, and when it is out of date.
pub struct ConfigReload {
    overrides: ThemeOverrides,
    base_styles: Styles,
    layout: Node,
    has_custom_layout: bool,
    icons: HashMap<String, Vec<u8>>,
    /// Newest watched mtime as of the last reload; `None` until a file exists.
    stamp: Option<SystemTime>,
}

impl ConfigReload {
    /// Read the files once and layer the theme over `config`.
    ///
    /// `overrides` is passed in because the caller already loaded it before
    /// the window existed.
    pub fn new(config: &mut Config, overrides: ThemeOverrides) -> Self {
        let mut files = Self {
            overrides,
            base_styles: Styles::default(),
            layout: layout_spec::load(config),
            has_custom_layout: layout_spec::layout_path().exists(),
            icons: load_icon_overrides(),
            stamp: watch_time(),
        };
        files.layer(config);
        files
    }

    /// True once a watched file changed since the last call.
    ///
    /// Recording the new stamp here is what keeps one edit to one reload.
    pub fn stale(&mut self) -> bool {
        let Some(mtime) = watch_time() else {
            return false;
        };
        if Some(mtime) == self.stamp {
            return false;
        }
        self.stamp = Some(mtime);
        true
    }

    /// Re-read every file and layer the theme over `config` again.
    pub fn reload(&mut self, config: &mut Config) {
        self.overrides = theme::load_overrides();
        self.layer(config);
        self.layout = layout_spec::load(config);
        self.has_custom_layout = layout_spec::layout_path().exists();
        self.icons = load_icon_overrides();
    }

    /// True if a custom `layout.json` file was present on the last load.
    pub fn has_custom_layout(&self) -> bool {
        self.has_custom_layout
    }

    /// Snapshot the user's own styles, then let the theme fill the gaps.
    fn layer(&mut self, config: &mut Config) {
        self.base_styles = config.styles.clone();
        config.styles.fill_from(&self.overrides.styles);
    }

    /// Colours from `theme.toml` or the active theme's `colors.toml`.
    pub fn overrides(&self) -> &ThemeOverrides {
        &self.overrides
    }

    /// Surface styles as written by the user, before theme overrides.
    pub fn base_styles(&self) -> &Styles {
        &self.base_styles
    }

    /// Parsed `layout.json`.
    pub fn layout(&self) -> &Node {
        &self.layout
    }

    /// User icon replacement for `name`, from `icons/<name>.svg`.
    pub fn icon(&self, name: &str) -> Option<&[u8]> {
        self.icons.get(name).map(Vec::as_slice)
    }
}

fn load_icon_overrides() -> HashMap<String, Vec<u8>> {
    let mut overrides = HashMap::new();
    let dir = crate::config::config_dir().join("icons");
    let Ok(entries) = fs::read_dir(&dir) else {
        return overrides;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svg") {
            continue;
        }
        let Some(name) = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
        else {
            continue;
        };
        if let Ok(bytes) = fs::read(&path) {
            overrides.insert(name, bytes);
        }
    }
    overrides
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn push_dir_mtimes(dir: &Path, depth: usize, times: &mut Vec<Option<SystemTime>>) {
    times.push(file_mtime(dir));
    if depth >= 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            push_dir_mtimes(&path, depth + 1, times);
        } else {
            times.push(file_mtime(&path));
        }
    }
}

/// Newest mtime among the files whose contents are re-read on reload.
fn watch_time() -> Option<SystemTime> {
    let config_dir = crate::config::config_dir();
    let plugins = crate::plugin_manifest::plugins_dir();
    let icons = config_dir.join("icons");
    let mut times = vec![
        file_mtime(&config_dir),
        file_mtime(&crate::config::config_path()),
        file_mtime(&crate::theme::overrides_path()),
        file_mtime(&crate::layout_spec::layout_path()),
        file_mtime(&crate::themes::active_pointer_path()),
        file_mtime(&crate::themes::themes_dir()),
        file_mtime(&icons),
    ];
    if let Some(id) = crate::themes::active_id() {
        let dir = crate::themes::themes_dir().join(id);
        times.push(file_mtime(&dir.join("layout.toml")));
        times.push(file_mtime(&dir.join("colors.toml")));
    }
    if let Ok(entries) = fs::read_dir(&icons) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("svg") {
                times.push(file_mtime(&path));
            }
        }
    }
    push_dir_mtimes(&plugins, 0, &mut times);
    times.into_iter().flatten().max()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Config::save` writes `base_styles`, so theme colours must never land
    /// there; explicit `[styles.*]` must still beat the theme.
    #[test]
    fn theme_styles_stay_out_of_the_base_styles() {
        let mut config = Config::default();
        config.styles.status.background = Some("#111111".to_owned());
        let mut overrides = ThemeOverrides::default();
        overrides.styles.status.background = Some("#222222".to_owned());
        overrides.styles.toolbar.background = Some("#333333".to_owned());

        let files = ConfigReload::new(&mut config, overrides);

        assert_eq!(
            config.styles.status.background.as_deref(),
            Some("#111111"),
            "explicit config wins over the theme"
        );
        assert_eq!(
            config.styles.toolbar.background.as_deref(),
            Some("#333333"),
            "the theme fills what the user left out"
        );
        assert_eq!(
            files.base_styles().status.background.as_deref(),
            Some("#111111")
        );
        assert_eq!(
            files.base_styles().toolbar.background,
            None,
            "the theme must not leak into the saved config"
        );
    }
}
