use std::sync::Arc;

use gpui_kit::component::text::TextView;
use gpui_kit::*;

use crate::app::MdPad;

/// Named places in the interface a module can fill.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Toolbar,
    Editor,
    Preview,
    Sidebar,
}

impl Slot {
    /// Name used in `[slots]` of the config.
    pub fn key(self) -> &'static str {
        match self {
            Slot::Toolbar => "toolbar",
            Slot::Editor => "editor",
            Slot::Preview => "preview",
            Slot::Sidebar => "sidebar",
        }
    }

    /// Parse a name from `[slots]` or a plugin manifest.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "toolbar" => Some(Slot::Toolbar),
            "editor" => Some(Slot::Editor),
            "preview" => Some(Slot::Preview),
            "sidebar" => Some(Slot::Sidebar),
            _ => None,
        }
    }
}

/// A module that extends the Markdown preview (formulas, diagrams, etc.).
///
/// The preview applies every enabled enhancer to its `TextView` before
/// rendering, so a module can register `gpui_base::text::MarkdownPlugin`s
/// without replacing the preview slot.
pub trait MarkdownEnhancer: Send + Sync {
    /// Stable name, used in diagnostics.
    fn name(&self) -> &'static str;

    /// Attach the module's Markdown plugins to the preview view.
    /// `width` is the current content column width in logical pixels.
    fn apply(&self, view: TextView, config: &crate::config::Config, width: f32) -> TextView;

    /// Whether this enhancer renders math expressions (`$…$` / `$$…$$`).
    fn handles_math(&self) -> bool {
        false
    }

    /// Whether this enhancer renders fenced code blocks tagged with `lang`.
    fn handles_code_block(&self, _lang: &str) -> bool {
        false
    }

    /// Monotonic revision bumped whenever async renders finish so editors remeasure rows.
    fn widget_revision(&self) -> u64 {
        0
    }

    /// Render a math expression directly as an element (used by `tuff-live` Live Preview).
    fn render_math(
        &self,
        _tex: &str,
        _display: bool,
        _config: &crate::config::Config,
        _width: f32,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        None
    }

    /// Render a fenced code block directly as an element (used by `tuff-live` Live Preview).
    fn render_code_block(
        &self,
        _lang: &str,
        _code: &str,
        _config: &crate::config::Config,
        _width: f32,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        None
    }
}

/// Collect enhancers from the enabled module registry.
pub fn markdown_enhancers(modules: &Registry) -> Vec<Arc<dyn MarkdownEnhancer>> {
    modules
        .iter()
        .filter_map(|module| module.markdown_enhancer())
        .collect()
}

/// One editable option a module exposes to the settings window.
#[derive(Clone, Debug)]
pub struct SettingField {
    pub key: &'static str,
    pub label: &'static str,
    pub label_en: Option<&'static str>,
    pub kind: SettingKind,
}

impl SettingField {
    pub fn label_for(&self, lang: crate::i18n::Lang) -> &'static str {
        match lang {
            crate::i18n::Lang::Ru => self.label,
            crate::i18n::Lang::En => self.label_en.unwrap_or(self.label),
        }
    }
}

#[derive(Clone, Debug)]
pub enum SettingKind {
    Toggle {
        default: bool,
    },
    Number {
        default: f32,
        min: f32,
        max: f32,
        step: f32,
    },
    Text {
        default: &'static str,
    },
}

/// A replaceable part of the application.
///
/// Modules never talk to each other: they get the kernel API (`MdPad`),
/// the window and the module context, and return an element for their slot.
/// Static description of a module: what it is called, which slot it fills
/// and which status bar items it contributes.
#[derive(Clone, Debug)]
pub struct ModuleManifest {
    pub id: &'static str,
    pub title: &'static str,
    pub slot: Option<Slot>,
    pub status_items: &'static [&'static str],
}

pub trait Module: Send + Sync {
    /// Stable identifier, also used in the settings window.
    fn id(&self) -> &'static str;

    /// Human readable name for the settings window.
    fn title(&self) -> &'static str {
        self.id()
    }

    /// Options this module exposes; the settings window renders them by schema.
    fn settings(&self) -> Vec<SettingField> {
        Vec::new()
    }

    /// Slot this module occupies, if any.
    fn slot(&self) -> Option<Slot> {
        None
    }

    /// Render the module for `slot`. `width` is the space the kernel
    /// reserved for the slot.
    fn render(
        &self,
        slot: Slot,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let _ = (slot, width, window, app, cx);
        None
    }

    /// Render an optional header attached to the top of the window when the
    /// theme places the toolbar in the editor column.
    fn render_header(
        &self,
        width: Option<f32>,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let _ = (width, window, app, cx);
        None
    }

    /// Optional Markdown preview extension. The preview applies all enabled
    /// enhancers to its `TextView` in registration order.
    fn markdown_enhancer(&self) -> Option<Arc<dyn MarkdownEnhancer>> {
        None
    }

    /// Identifiers this module contributes to the status bar.
    ///
    /// They are listed in `config.toml` (`status.left` / `status.right`),
    /// so the user decides which ones are visible and in what order.
    fn status_items(&self) -> &'static [&'static str] {
        &[]
    }

    /// Manifest used for validation and the settings window.
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            id: self.id(),
            title: self.title(),
            slot: self.slot(),
            status_items: self.status_items(),
        }
    }

    /// Called when a declarative widget produced by this module fires an
    /// action (for example a button click).
    fn command(&self, action: &str) {
        let _ = action;
    }

    /// Like [`Module::command`], but carries a text payload (inputs).
    fn command_text(&self, action: &str, text: &str) {
        let _ = text;
        self.command(action);
    }

    /// Like [`Module::command`], but carries a numeric payload (steppers,
    /// sliders). The default forwards to `command` without the value.
    fn command_action(&self, action: &str, value: Option<f64>) {
        let _ = value;
        self.command(action);
    }

    /// Runtime problems worth showing in the settings window.
    ///
    /// The config checks above catch typos; this is for things only a module
    /// knows at runtime, such as a WASM plugin that ran out of fuel.
    fn diagnostics(&self) -> Vec<String> {
        Vec::new()
    }

    /// Render one status bar item by its id.
    fn status_item(
        &self,
        id: &str,
        window: &mut Window,
        app: &mut MdPad,
        cx: &mut Context<MdPad>,
    ) -> Option<AnyElement> {
        let _ = (id, window, app, cx);
        None
    }
}

/// The set of modules the application enabled, built by the host crate.
///
/// Owned instead of `&'static`: a rebuilt registry (a plugin was saved, a
/// module toggled) drops the modules it no longer uses, so a long editing
/// session does not accumulate WASM instances.
pub type Registry = Arc<[Arc<dyn Module>]>;

/// Builds a module registry from the current config. The composition root
/// supplies this so the kernel can rebuild it when modules are toggled.
pub type ModuleBuilder = fn(&crate::config::Config) -> Registry;

/// Config and plugin-directory fingerprint for the enabled module set.
pub fn composition_signature(config: &crate::config::Config) -> String {
    let mut out = String::new();
    for id in &config.modules.enabled {
        out.push_str("m:");
        out.push_str(id);
        out.push('\n');
    }
    for (slot, id) in &config.slots {
        out.push_str("s:");
        out.push_str(slot);
        out.push('=');
        out.push_str(id);
        out.push('\n');
    }
    let plugins = crate::plugin_manifest::plugins_dir();
    if let Ok(entries) = std::fs::read_dir(&plugins) {
        let mut roots: Vec<std::path::PathBuf> =
            entries.flatten().map(|entry| entry.path()).collect();
        roots.sort();
        for path in roots {
            if path.is_dir() {
                push_tree_signature(&plugins, &path, &mut out, 0);
            } else if matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("wasm") | Some("wat")
            ) {
                push_path_signature(&plugins, &path, &mut out);
            }
        }
    }
    out
}

fn push_path_signature(root: &std::path::Path, path: &std::path::Path, out: &mut String) {
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let relative = path.strip_prefix(root).unwrap_or(path);
    out.push_str("p:");
    out.push_str(&relative.to_string_lossy());
    out.push(':');
    out.push_str(&modified.to_string());
    out.push('\n');
}

fn push_tree_signature(
    root: &std::path::Path,
    dir: &std::path::Path,
    out: &mut String,
    depth: usize,
) {
    push_path_signature(root, dir, out);
    if depth >= 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            push_tree_signature(root, &path, out, depth + 1);
        } else {
            push_path_signature(root, &path, out);
        }
    }
}

/// The module that fills `slot`.
///
/// `[slots]` in the config may point a slot at any registered module by id;
/// without an explicit binding the module's own `slot()` is used.
pub fn slot_module(
    modules: &Registry,
    config: &crate::config::Config,
    slot: Slot,
) -> Option<Arc<dyn Module>> {
    if let Some(id) = config.slots.get(slot.key()) {
        if let Some(module) = module_by_id(modules, id) {
            return Some(module);
        }
    }
    modules
        .iter()
        .find(|module| module.slot() == Some(slot))
        .cloned()
}

/// A registered module by id.
pub fn module_by_id(modules: &Registry, id: &str) -> Option<Arc<dyn Module>> {
    modules.iter().find(|module| module.id() == id).cloned()
}

/// Problems in the config that are worth showing to the user.
pub fn validate(config: &crate::config::Config, modules: &Registry) -> Vec<String> {
    let mut problems = Vec::new();
    for id in &config.modules.enabled {
        if module_by_id(modules, id).is_none() {
            problems.push(format!("модуль не найден: {id}"));
        }
    }
    for item in config.status.left.iter().chain(config.status.right.iter()) {
        if status_module(modules, item).is_none() {
            problems.push(format!("элемент статус-бара не найден: {item}"));
        }
    }
    for (slot, id) in &config.slots {
        if Slot::from_key(slot).is_none() {
            problems.push(format!("неизвестный слот: {slot}"));
        }
        if module_by_id(modules, id).is_none() {
            problems.push(format!("слот {slot}: модуль не найден: {id}"));
        }
    }
    for module in modules.iter() {
        problems.extend(module.diagnostics());
    }
    problems
}

/// The module that contributes the status bar item `id`.
pub fn status_module(modules: &Registry, id: &str) -> Option<Arc<dyn Module>> {
    modules
        .iter()
        .find(|module| module.status_items().contains(&id))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::{composition_signature, markdown_enhancers, MarkdownEnhancer, Module, Registry};
    use gpui_kit::component::text::TextView;
    use std::sync::Arc;

    struct DummyEnhancer;

    impl MarkdownEnhancer for DummyEnhancer {
        fn name(&self) -> &'static str {
            "dummy"
        }

        fn apply(&self, view: TextView, _config: &crate::config::Config, _width: f32) -> TextView {
            view
        }
    }

    struct DummyModule;

    impl Module for DummyModule {
        fn id(&self) -> &'static str {
            "dummy.module"
        }

        fn markdown_enhancer(&self) -> Option<Arc<dyn MarkdownEnhancer>> {
            Some(Arc::new(DummyEnhancer))
        }
    }

    #[test]
    fn signature_tracks_enabled_modules_and_slots() {
        let mut config = crate::config::Config::default();
        let before = composition_signature(&config);
        config.modules.enabled.push("formula".to_owned());
        assert_ne!(before, composition_signature(&config));
        config
            .slots
            .insert("preview".to_owned(), "formula.preview".to_owned());
        assert_ne!(
            composition_signature(&config),
            composition_signature(&crate::config::Config::default())
        );
    }

    #[test]
    fn enabled_enhancers_are_collected_from_modules() {
        let modules: Registry = Arc::from(vec![Arc::new(DummyModule) as Arc<dyn Module>]);
        let enhancers = markdown_enhancers(&modules);
        assert_eq!(enhancers.len(), 1);
        assert_eq!(enhancers[0].name(), "dummy");
    }

    /// A typo in `[slots]` used to read as a missing module only; the key
    /// itself is reported now.
    #[test]
    fn an_unknown_slot_key_is_reported() {
        let mut config = crate::config::Config::default();
        config
            .slots
            .insert("siedbar".to_owned(), "sidebar".to_owned());
        let modules: Registry = Arc::from(vec![Arc::new(DummyModule) as Arc<dyn Module>]);
        let problems = super::validate(&config, &modules);
        assert!(
            problems.iter().any(|p| p.contains("неизвестный слот")),
            "{problems:?}"
        );
    }
}
