#![recursion_limit = "2048"]
//! mdpad kernel.
//!
//! Fixed API every module builds on: the document, commands, slots,
//! configuration and persistence. Modules live in separate crates.

pub mod app;
pub mod config;
pub mod copy;
pub mod format;
pub mod fsx;
pub mod i18n;
pub mod icons;
pub mod images;
pub mod layout_spec;
pub mod live_widgets;
pub mod module;
pub mod plugin_manifest;
pub mod preset;
pub mod reload;
pub mod settings;
pub mod store;
pub mod theme;
pub mod themes;
pub mod vault;
pub mod vault_ops;
pub mod vim;
mod vim_exec;
pub mod vim_state;
pub mod watcher;

pub use app::MdPad;
