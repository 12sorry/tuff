//! Symlink and depth safety of recursive folder copies.
//!
//! The copy walk must treat a link as a leaf: following `a -> ..` or a link to
//! `/etc` can loop or escape the source tree. These tests build the hostile
//! trees by hand and assert the walk stops with a clear error or leaves the
//! link out — never that it hangs or copies the target.
//!
//! Unix-only by construction: the fixtures need `std::os::unix::fs::symlink`.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mdpad_core::copy::{self, SymlinkPolicy, MAX_COPY_DEPTH};
use mdpad_core::plugin_manifest;
use mdpad_core::vault_ops::VaultOps;

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mdpad-copy-{tag}-{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
}

#[test]
fn ordinary_folders_copy_exactly_as_before() {
    let root = temp_dir("plain");
    let source = root.join("source");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    write(&source.join("a.md"), "a");
    write(&source.join("nested/b.md"), "b");

    let destination = root.join("copy");
    let report = copy::copy_dir(&source, &destination, SymlinkPolicy::Refuse).unwrap();

    assert_eq!(report.files, 2);
    assert_eq!(report.dirs, 2, "nested and its empty child");
    assert!(report.skipped.is_empty());
    assert_eq!(fs::read_to_string(destination.join("a.md")).unwrap(), "a");
    assert_eq!(
        fs::read_to_string(destination.join("nested/b.md")).unwrap(),
        "b"
    );
    assert!(destination.join("nested/empty").is_dir());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_symlink_loop_is_refused_instead_of_followed() {
    let root = temp_dir("loop-refuse");
    let source = root.join("source");
    fs::create_dir_all(source.join("notes")).unwrap();
    write(&source.join("notes/a.md"), "a");
    // `notes/up` resolves to `source`, i.e. its own ancestor.
    symlink("..", source.join("notes/up")).unwrap();

    let destination = root.join("copy");
    let error = copy::copy_dir(&source, &destination, SymlinkPolicy::Refuse).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert!(
        error.to_string().contains("notes/up"),
        "the message names the link: {error}"
    );
    // The link was not recreated, and the walk did not descend through it.
    assert!(fs::symlink_metadata(destination.join("notes/up")).is_err());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_symlink_loop_is_skipped_for_a_vault_copy() {
    let root = temp_dir("loop-skip");
    let source = root.join("source");
    fs::create_dir_all(source.join("notes")).unwrap();
    write(&source.join("notes/a.md"), "a");
    symlink("..", source.join("notes/up")).unwrap();

    let destination = root.join("copy");
    let report = copy::copy_dir(&source, &destination, SymlinkPolicy::Skip).unwrap();

    assert_eq!(report.files, 1);
    assert_eq!(
        report.skipped,
        vec![source.join("notes/up")],
        "the skipped link is reported, not silently lost"
    );
    assert_eq!(
        fs::read_to_string(destination.join("notes/a.md")).unwrap(),
        "a"
    );
    assert!(fs::symlink_metadata(destination.join("notes/up")).is_err());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_symlink_out_of_the_tree_never_copies_its_target() {
    let root = temp_dir("outside");
    let source = root.join("source");
    fs::create_dir_all(source.join("notes")).unwrap();
    write(&source.join("notes/a.md"), "a");
    symlink("/etc", source.join("outside")).unwrap();

    // Refusing stops the whole copy and names the link.
    let refused = root.join("refused");
    let error = copy::copy_dir(&source, &refused, SymlinkPolicy::Refuse).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert!(error.to_string().contains("outside"), "{error}");

    // Skipping produces a copy of the real tree with no link and no /etc.
    let copied = root.join("copied");
    let report = copy::copy_dir(&source, &copied, SymlinkPolicy::Skip).unwrap();
    assert_eq!(report.skipped, vec![source.join("outside")]);
    assert!(fs::symlink_metadata(copied.join("outside")).is_err());
    assert!(!copied.join("passwd").exists());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_chain_past_the_depth_limit_fails_cleanly() {
    let root = temp_dir("deep");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    let mut leaf = source.clone();
    // One level deeper than the limit: root is 0, each `d` adds one.
    for _ in 0..=MAX_COPY_DEPTH {
        leaf = leaf.join("d");
        fs::create_dir(&leaf).unwrap();
    }

    let destination = root.join("copy");
    let error = copy::copy_dir(&source, &destination, SymlinkPolicy::Refuse).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert!(error.to_string().contains("глубже"), "{error}");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_chain_within_the_depth_limit_is_copied() {
    let root = temp_dir("deep-ok");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    let mut leaf = source.clone();
    for _ in 0..MAX_COPY_DEPTH {
        leaf = leaf.join("d");
        fs::create_dir(&leaf).unwrap();
    }
    write(&leaf.join("a.md"), "a");

    let destination = root.join("copy");
    let report = copy::copy_dir(&source, &destination, SymlinkPolicy::Refuse).unwrap();
    assert_eq!(report.files, 1);
    assert_eq!(report.dirs, MAX_COPY_DEPTH);

    let mut copied = destination.clone();
    for _ in 0..MAX_COPY_DEPTH {
        copied = copied.join("d");
    }
    assert_eq!(fs::read_to_string(copied.join("a.md")).unwrap(), "a");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn vault_copy_skips_links_and_reports_them() {
    let root = temp_dir("vault");
    let source = root.join("folder");
    fs::create_dir_all(&source).unwrap();
    write(&source.join("a.md"), "a");
    symlink("..", source.join("up")).unwrap();

    let mut ops = VaultOps::default();
    let destination = root.join("folder copy");
    ops.copy_entry(&source, &destination).unwrap();

    assert_eq!(ops.last_copy_skipped(), &[source.join("up")]);
    assert_eq!(fs::read_to_string(destination.join("a.md")).unwrap(), "a");
    assert!(fs::symlink_metadata(destination.join("up")).is_err());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn plugin_install_refuses_a_linked_package_and_leaves_nothing_behind() {
    let root = temp_dir("plugin");
    // `config_dir()` reads this on every call; only this test binary uses it.
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));

    let source = root.join("linked-plugin");
    fs::create_dir_all(&source).unwrap();
    write(&source.join("manifest.toml"), "name = \"Linked\"\n");
    symlink("/etc", source.join("outside")).unwrap();

    let error = plugin_manifest::install(&source).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    let installed = plugin_manifest::plugins_dir().join("linked-plugin");
    assert!(
        !installed.exists(),
        "a refused install must not look installed"
    );

    // A package without links still installs.
    let clean = root.join("clean-plugin");
    fs::create_dir_all(&clean).unwrap();
    write(&clean.join("manifest.toml"), "name = \"Clean\"\n");
    write(&clean.join("main.wat"), "(module)");
    let destination = plugin_manifest::install(&clean).unwrap();
    assert_eq!(
        fs::read_to_string(destination.join("main.wat")).unwrap(),
        "(module)"
    );

    fs::remove_dir_all(&root).unwrap();
}
