//! ABI gate in `load_plugins`: a plugin built for a newer host ABI is refused
//! before its wasm is parsed, and a legacy manifest still loads.
//!
//! Integration test for the same reason as `host.rs`: in-crate `#[test]` code
//! against the wasm/GPUI types makes rustc crawl.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mdpad_core::module::{validate, Module, Registry};
use mdpad_core::plugin_manifest::HOST_ABI;
use mdpad_mod_wasm::load_plugins;

/// A valid guest: the host must still load packages without an `abi` field.
const TEXT: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32) i32.const 0)
  (func (export "result_len") (result i32) (i32.const 0)))"#;

/// `abi = 2` plus bytes that are not wasm at all: if the host parsed the
/// entry instead of refusing it up front, the plugin would vanish silently.
const FUTURE_ABI: &str = "name = \"Future\"\nmain = \"main.wasm\"\nabi = 3\n";
const NO_ABI: &str = "name = \"Legacy\"\nmain = \"main.wat\"\n";

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("mdpad-abi-{tag}-{}-{stamp}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("temp dir");
    root
}

/// Write `<root>/future/` as a plugin package and load it as `wasm.future`.
fn load_package(root: &Path, manifest: &str, main: &str, bytes: &[u8]) -> Vec<Arc<dyn Module>> {
    let package = root.join("future");
    fs::create_dir_all(&package).expect("package dir");
    fs::write(package.join("manifest.toml"), manifest).expect("manifest");
    fs::write(package.join(main), bytes).expect("entry");
    let mut registry: Vec<Arc<dyn Module>> = Vec::new();
    load_plugins(root, &["wasm.future".to_owned()], &mut registry);
    registry
}

#[test]
fn future_abi_is_refused_with_a_diagnostic() {
    let root = temp_dir("future");
    let registry = load_package(&root, FUTURE_ABI, "main.wasm", b"not a wasm module");
    let _ = fs::remove_dir_all(&root);

    assert_eq!(registry.len(), 1, "the refused plugin stays visible");
    let plugin = &registry[0];
    assert_eq!(plugin.id(), "wasm.future");
    assert_eq!(plugin.status_items(), &["wasm.future"]);
    let diagnostics = plugin.diagnostics().join("\n");
    assert!(diagnostics.contains("ABI 3"), "{diagnostics}");
    assert!(
        diagnostics.contains(&format!("ABI {HOST_ABI}")),
        "{diagnostics}"
    );
    assert!(
        plugin.diagnostics()[0].contains("не загружен"),
        "{diagnostics}"
    );

    // The refusal reaches the status bar/warnings instead of reading as a
    // missing module: an enabled plugin that simply vanished would be the
    // confusing failure this gate is meant to replace.
    let mut config = mdpad_core::config::Config::default();
    config.modules.enabled = vec!["wasm.future".to_owned()];
    let registry: Registry = Arc::from(registry);
    let problems = validate(&config, &registry);
    assert!(
        problems.iter().any(|problem| problem.contains("ABI 3")),
        "{problems:?}"
    );
    assert!(
        !problems
            .iter()
            .any(|problem| problem.contains("модуль не найден: wasm.future")),
        "{problems:?}"
    );
}

#[test]
fn manifest_without_abi_still_loads() {
    let root = temp_dir("legacy");
    let registry = load_package(&root, NO_ABI, "main.wat", TEXT.as_bytes());
    let _ = fs::remove_dir_all(&root);

    assert_eq!(registry.len(), 1, "a legacy manifest keeps loading");
    let diagnostics = registry[0].diagnostics();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

/// A syntactically broken `manifest.toml` must not read as "no manifest":
/// the enabled plugin then vanishes without a word.
#[test]
fn a_broken_manifest_is_rejected_with_a_diagnostic() {
    let root = temp_dir("broken");
    let registry = load_package(
        &root,
        "name = \"Broken\"\nmain = \n",
        "main.wat",
        TEXT.as_bytes(),
    );
    let _ = fs::remove_dir_all(&root);

    assert_eq!(registry.len(), 1, "the refused plugin stays visible");
    let diagnostics = registry[0].diagnostics().join("\n");
    assert!(diagnostics.contains("manifest"), "{diagnostics}");
    assert!(diagnostics.contains("wasm.future"), "{diagnostics}");
}

/// A manifest naming an entry point that is not there reports the missing
/// file instead of silently trying the conventional names.
#[test]
fn a_missing_entry_point_is_rejected_with_a_diagnostic() {
    let root = temp_dir("missing");
    let registry = load_package(
        &root,
        "name = \"Missing\"\nmain = \"missing.wasm\"\n",
        "main.wat",
        TEXT.as_bytes(),
    );
    let _ = fs::remove_dir_all(&root);

    assert_eq!(registry.len(), 1);
    let diagnostics = registry[0].diagnostics().join("\n");
    assert!(diagnostics.contains("missing.wasm"), "{diagnostics}");
    assert!(diagnostics.contains("wasm.future"), "{diagnostics}");
}
