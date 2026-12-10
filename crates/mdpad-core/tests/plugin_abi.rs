//! Plugin manifest ABI gate.
//!
//! A manifest without `abi` predates the field and must keep loading as
//! ABI 1; a plugin built for a newer host ABI must be refused with a message
//! naming both versions. Integration test, not `#[cfg(test)]` inside
//! `plugin_manifest.rs`: mdpad-core links GPUI, and in-crate test modules make
//! rustc grind on those types.

use mdpad_core::plugin_manifest::{abi_problem, parse, HOST_ABI, LEGACY_ABI};

const HEADER: &str = "name = \"Demo\"\nversion = \"0.1.0\"\nmain = \"main.wat\"\n";

fn manifest(extra: &str) -> mdpad_core::plugin_manifest::PluginManifest {
    parse(&format!("{HEADER}{extra}")).expect("manifest parses")
}

#[test]
fn missing_abi_is_legacy_abi_one() {
    let manifest = manifest("");
    assert_eq!(manifest.abi, None);
    assert_eq!(manifest.abi(), LEGACY_ABI);
    assert_eq!(
        abi_problem(&manifest),
        None,
        "legacy manifests keep loading"
    );
}

#[test]
fn explicit_abi_one_and_two_are_accepted() {
    for abi in [1, 2] {
        let manifest = manifest(&format!("abi = {abi}\n"));
        assert_eq!(manifest.abi, Some(abi));
        assert_eq!(abi_problem(&manifest), None);
    }
}

#[test]
fn future_abi_is_rejected_naming_both_versions() {
    let manifest = manifest("abi = 3\n");
    let problem = abi_problem(&manifest).expect("ABI 3 is refused");
    assert!(problem.contains("ABI 3"), "{problem}");
    assert!(problem.contains(&format!("ABI {HOST_ABI}")), "{problem}");
}

#[test]
fn abi_v2_manifest_parses_refresh_code_blocks_and_permissions() {
    let manifest = manifest(
        "abi = 2\nrefresh_secs = 900\ncode_blocks = [\"weather\", \"chart\"]\n\n[permissions]\nhttp = [\"api.open-meteo.com\"]\n",
    );
    assert_eq!(manifest.refresh_secs, Some(900));
    assert_eq!(manifest.code_blocks, vec!["weather", "chart"]);
    assert_eq!(manifest.permissions.http, vec!["api.open-meteo.com"]);
    assert!(manifest
        .check_http_url("https://api.open-meteo.com/v1/forecast")
        .is_ok());
    assert!(manifest
        .check_http_url("http://api.open-meteo.com/v1/forecast")
        .is_err());
    assert!(manifest.check_http_url("https://evil.example.com").is_err());
}

#[test]
fn abi_zero_is_malformed_not_legacy() {
    // Versions start at 1: `abi = 0` is a broken manifest, not an old one.
    let manifest = manifest("abi = 0\n");
    let problem = abi_problem(&manifest).expect("ABI 0 is refused");
    assert!(problem.contains("ABI 0"), "{problem}");
    assert!(problem.contains(&format!("ABI {HOST_ABI}")), "{problem}");
}
