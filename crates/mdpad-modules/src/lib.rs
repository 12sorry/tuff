//! Composition root.
//!
//! The only place that knows which module crates exist. The host (`mdpad`)
//! depends on this crate, not on individual modules: adding or removing a
//! module is a one-line change here.

use std::sync::{Arc, OnceLock};

use mdpad_core::config::Config;
use mdpad_core::module::{Module, Registry};

/// Every module the build ships with, in registration order.
///
/// Built once; the `Arc`s are cheap to clone into each registry, and a
/// registry rebuild drops only the modules it stops using.
pub fn available() -> &'static [Arc<dyn Module>] {
    static MODULES: OnceLock<Vec<Arc<dyn Module>>> = OnceLock::new();
    MODULES.get_or_init(|| {
        vec![
            Arc::new(mdpad_mod_toolbar::Toolbar),
            Arc::new(mdpad_mod_editor::Editor),
            Arc::new(mdpad_mod_preview::Preview),
            Arc::new(mdpad_mod_sidebar::Sidebar),
            Arc::new(mdpad_mod_status::Panel),
            Arc::new(mdpad_mod_status::Divider),
            Arc::new(mdpad_mod_status::Folders),
            Arc::new(mdpad_mod_status::Notes),
            Arc::new(mdpad_mod_status::Words),
            Arc::new(mdpad_mod_status::Chars),
            Arc::new(mdpad_mod_status::Lines),
            Arc::new(mdpad_mod_status::StateItem),
            Arc::new(mdpad_mod_status::NoteItem),
            Arc::new(mdpad_mod_status::ModesItem),
            Arc::new(mdpad_mod_status::SettingsButton),
        ]
    })
}

/// `(id, title)` metadata for every built-in module, including disabled ones.
pub fn available_modules() -> Vec<(&'static str, &'static str)> {
    available()
        .iter()
        .map(|module| (module.id(), module.title()))
        .collect()
}

/// Modules enabled by the config, plus runtime WASM plugins.
pub fn build(config: &Config) -> Registry {
    let mut modules: Vec<Arc<dyn Module>> = available()
        .iter()
        .filter(|module| config.modules.enabled.iter().any(|id| id == module.id()))
        .cloned()
        .collect();

    mdpad_mod_wasm::load_plugins(
        &mdpad_mod_wasm::plugins_dir(),
        &config.modules.enabled,
        &mut modules,
    );

    Arc::from(modules)
}
