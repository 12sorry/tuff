//! Host-side metadata for a plugin package.
//!
//! A package is a directory under `~/.config/mdpad/plugins/`:
//!
//! ```text
//! my-plugin/
//! ├── manifest.toml   # name/description/version/main/slot
//! └── plugin.wasm
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Version of the WASM plugin ABI this host implements.
///
/// A plugin only runs when its manifest's `abi` is at most this number: a
/// guest built against a newer ABI may expect exports or memory layout this
/// host does not provide, so calling it would trap inside `wasmi` instead of
/// failing with a reason the user can act on.
pub const HOST_ABI: u32 = 2;

/// ABI assumed for a manifest written before the `abi` field existed.
///
/// The original exports (`alloc`/`render`/`ui`/`panel`/`math`/`manifest`)
/// are ABI 1, so old packages keep loading unchanged.
pub const LEGACY_ABI: u32 = 1;

/// Explicit capability grants declared in `[permissions]` of `manifest.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PluginPermissions {
    /// Allowed hostnames for `mdpad::http_get` (HTTPS, or HTTP for localhost/127.0.0.1).
    pub http: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PluginManifest {
    pub name: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    /// Host ABI the plugin was built against; absent means [`LEGACY_ABI`].
    pub abi: Option<u32>,
    /// Entry point relative to the package, e.g. `plugin.wasm`.
    pub main: Option<String>,
    /// Optional slot hint: toolbar / editor / preview / sidebar.
    pub slot: Option<String>,
    /// Periodic refresh interval in seconds for dynamic widgets (ABI 2+).
    pub refresh_secs: Option<u64>,
    /// Markdown fenced code-block languages rendered by this plugin (ABI 2+).
    pub code_blocks: Vec<String>,
    /// Capabilities requested by the plugin (ABI 2+).
    pub permissions: PluginPermissions,
}

impl PluginManifest {
    /// ABI the plugin was built against.
    ///
    /// Manifests without the field predate it and target ABI [`LEGACY_ABI`].
    pub fn abi(&self) -> u32 {
        self.abi.unwrap_or(LEGACY_ABI)
    }

    /// Check whether `url` is permitted by `[permissions] http`.
    /// Returns `Ok(())` when allowed or `Err(reason)` when blocked.
    pub fn check_http_url(&self, url: &str) -> Result<(), String> {
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| "URL должен начинаться с https://".to_owned())?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = authority
            .rsplit('@')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if host.is_empty() {
            return Err("в URL не указан хост".to_owned());
        }
        let is_local = matches!(host.as_str(), "localhost" | "127.0.0.1");
        if scheme != "https" && !(scheme == "http" && is_local) {
            return Err("разрешён только HTTPS (или HTTP для localhost)".to_owned());
        }
        let allowed = self.permissions.http.iter().any(|entry| {
            let entry = entry.trim().to_ascii_lowercase();
            !entry.is_empty() && entry == host
        });
        if !allowed {
            return Err(format!("доступ к {host} не разрешён в [permissions] http"));
        }
        Ok(())
    }

    /// Human-readable summary of requested permissions for Settings → Plugins.
    pub fn permissions_summary(&self) -> Option<String> {
        if self.permissions.http.is_empty() {
            None
        } else {
            Some(format!("Сеть: {}", self.permissions.http.join(", ")))
        }
    }
}

/// Why this plugin cannot run on this host, if its ABI does not match.
///
/// The message names both versions so the user knows which side to update:
/// the plugin (`abi` in `manifest.toml`) or mdpad itself. ABI 0 is refused as
/// well — versions start at 1, so it is a malformed manifest, not a legacy one.
pub fn abi_problem(manifest: &PluginManifest) -> Option<String> {
    let abi = manifest.abi();
    if abi == 0 || abi > HOST_ABI {
        return Some(format!(
            "плагин собран под ABI {abi}, хост поддерживает ABI {HOST_ABI} — плагин не загружен"
        ));
    }
    None
}

pub fn plugins_dir() -> PathBuf {
    crate::config::config_dir().join("plugins")
}

/// Parse `manifest.toml` contents.
///
/// Kept separate from [`read`] so the ABI gate can be exercised without
/// touching the file system.
pub fn parse(raw: &str) -> Option<PluginManifest> {
    toml::from_str(raw).ok()
}

/// Read `manifest.toml` from a package directory, distinguishing missing files
/// from I/O or TOML syntax errors.
pub fn read_checked(dir: &Path) -> Result<Option<PluginManifest>, String> {
    let path = dir.join("manifest.toml");
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("не удалось прочитать manifest.toml: {err}")),
    };
    toml::from_str(&raw)
        .map(Some)
        .map_err(|err| format!("некорректный manifest.toml: {err}"))
}

/// Read `manifest.toml` from a package directory.
pub fn read(dir: &Path) -> Option<PluginManifest> {
    read_checked(dir).ok().flatten()
}

/// Resolve the plugin entry point: the manifest's explicit `main`, or the
/// first conventional file name when `main` is omitted.
pub fn main_file(dir: &Path, manifest: Option<&PluginManifest>) -> Option<PathBuf> {
    if let Some(main) = manifest.and_then(|manifest| manifest.main.as_deref()) {
        let relative = Path::new(main);
        let safe = !relative.is_absolute()
            && relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)));
        if !safe {
            return None;
        }
        let path = dir.join(relative);
        return path.is_file().then_some(path);
    }
    for name in ["plugin.wasm", "main.wasm", "plugin.wat", "main.wat"] {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Human name for a package directory or legacy single-file plugin.
pub fn display_name(path: &Path) -> String {
    if path.is_dir() {
        read(path)
            .and_then(|manifest| manifest.name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "plugin".to_owned())
            })
    } else {
        path.file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "plugin".to_owned())
    }
}

/// Copy a single-file plugin or a package directory into the plugin folder.
/// Returns the installed path. Existing packages are not overwritten.
pub fn install(source: &Path) -> std::io::Result<PathBuf> {
    let dir = plugins_dir();
    fs::create_dir_all(&dir)?;
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad plugin path"))?;
    let destination = dir.join(name);
    if destination.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("{} уже установлен", destination.display()),
        ));
    }
    if source.is_dir() {
        if let Err(error) =
            crate::copy::copy_dir(source, &destination, crate::copy::SymlinkPolicy::Refuse)
        {
            // The package was not copied whole, so it must not stay behind
            // looking installed: a retry would hit "already exists".
            let _ = fs::remove_dir_all(&destination);
            return Err(error);
        }
    } else {
        fs::copy(source, &destination)?;
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manifest_and_entry_resolve() {
        let root = std::env::temp_dir().join(format!("mdpad-plugin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("manifest.toml"),
            "name = \"Formula\"\nmain = \"plugin.wat\"\ndescription = \"math\"\n",
        )
        .unwrap();
        fs::write(root.join("plugin.wat"), "(module)").unwrap();
        let manifest = read(&root).expect("manifest");
        assert_eq!(manifest.name.as_deref(), Some("Formula"));
        assert_eq!(
            main_file(&root, Some(&manifest)).unwrap(),
            root.join("plugin.wat")
        );
        assert_eq!(display_name(&root), "Formula");
        let _ = fs::remove_dir_all(&root);
    }
}
