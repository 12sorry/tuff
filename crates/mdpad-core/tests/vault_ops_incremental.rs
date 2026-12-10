//! Differential proof for the sidebar's point updates.
//!
//! `VaultOps` edits the tree in place after a create, copy, move, rename or
//! delete. The only thing that makes that safe is that the tree is
//! indistinguishable from the one a full `vault::scan` builds, so this test
//! runs one operation sequence twice — once with point updates (checked against
//! a fresh scan after every single step) and once rescanning after every step —
//! and compares paths, order, names, counts and the expanded set.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mdpad_core::vault::{self, Node, Vault};
use mdpad_core::vault_ops::VaultOps;

#[test]
fn point_updates_equal_a_full_rescan() {
    let incremental_root = temp_dir("incremental");
    let control_root = temp_dir("control");
    build_vault(&incremental_root);
    build_vault(&control_root);

    let incremental = run(&incremental_root, true);
    let control = run(&control_root, false);

    // Same sequence, same fixture: the tree kept in place and the tree rebuilt
    // from scratch have to agree completely — notes count, ordering, expanded.
    assert_eq!(incremental, control);

    // And both agree with a last from-scratch scan of their own disk.
    let fresh = vault::scan(&incremental_root);
    assert_eq!(incremental.shape, shape_of(&fresh));
    assert_eq!(
        (incremental.notes, incremental.folders),
        (fresh.notes, fresh.folders)
    );

    // The sequence really did exercise the interesting shapes: a folder moved
    // out, a folder copied with its contents, notes trashed and recreated.
    assert!(incremental.notes >= 6, "{incremental:?}");
    assert!(incremental.folders >= 4, "{incremental:?}");
    assert!(incremental.expanded.contains(&"Проекты/Идеи".to_owned()));

    fs::remove_dir_all(&incremental_root).unwrap();
    fs::remove_dir_all(&control_root).unwrap();
}

#[test]
fn a_folder_the_tree_never_saw_falls_back_to_a_rescan() {
    let root = temp_dir("unseen");
    build_vault(&root);
    let mut ops = VaultOps::default();
    ops.set_vault(&root);

    // Appeared on disk after the scan: inserting into it cannot be placed from
    // the tree, so the operation has to rescan instead of guessing a parent.
    let sudden = root.join("внезапная");
    fs::create_dir_all(&sudden).unwrap();
    let note = ops.create_note(&sudden, "новая").unwrap();
    assert!(note.exists());

    let live = ops.vault().expect("vault open");
    assert_eq!(shape_of(live), shape_of(&vault::scan(&root)));
    assert!(
        live.children
            .iter()
            .any(|node| node.path == sudden && node.is_dir),
        "the rescan picked the new folder up: {:?}",
        live.children
    );

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn tree_mutations_refuse_to_guess() {
    let root = temp_dir("refuse");
    build_vault(&root);
    let mut tree = vault::scan(&root);
    let before = tree.clone();

    assert!(!tree.insert_subtree(&root.join("нет-такого.md")), "missing");
    assert!(
        !tree.insert_subtree(&root.join("Проекты/план.md")),
        "already listed"
    );
    assert!(
        !tree.insert_subtree(&root.join("assets/data.json")),
        "not a note"
    );
    assert!(
        !tree.insert_subtree(Path::new("/definitely/outside/заметка.md")),
        "outside the vault"
    );
    assert!(
        !tree.insert_subtree(&root.join(".скрытая.md")),
        "invisible name"
    );
    assert!(
        !tree.rename_subtree(&root.join("a.md"), &root.join("b.md")),
        "target exists"
    );
    assert!(
        !tree.rename_subtree(&root.join("a.md"), &root.join(".скрытая.md")),
        "target would be invisible"
    );
    assert!(
        !tree.remove_subtree(&root.join("Проекты/нет.md")),
        "never listed"
    );
    assert_eq!(tree, before, "a refused edit must leave the tree alone");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_invisible_rename_target_falls_back_to_a_rescan() {
    let root = temp_dir("invisible");
    build_vault(&root);
    let mut ops = VaultOps::default();
    ops.set_vault(&root);

    // The filesystem move works, but the new name is a dot-file, which the
    // scan never lists: the point update cannot represent it, so it rescans.
    ops.move_entry(&root.join("a.md"), &root.join(".скрытая.md"))
        .unwrap();
    assert!(root.join(".скрытая.md").exists());
    assert_eq!(
        shape_of(ops.vault().expect("vault open")),
        shape_of(&vault::scan(&root))
    );

    fs::remove_dir_all(&root).unwrap();
}

// --- the operation sequence -------------------------------------------

/// The operations the sidebar performs, in an order that moves, copies,
/// renames, trashes, recreates and deletes — with `step` after every one.
fn sequence(ops: &mut VaultOps, root: &Path, step: &mut impl FnMut(&mut VaultOps)) {
    let projects = root.join("Проекты");
    let ideas = projects.join("Идеи");
    let archive = root.join("Архив");

    ops.create_folder(&projects, "Идеи").unwrap();
    step(ops);

    let draft = ops.create_note(&ideas, "черновик").unwrap();
    step(ops);

    // Name collision: the second create gets «черновик 2».
    ops.create_note(&ideas, "черновик").unwrap();
    step(ops);

    // The user opens the new folder.
    ops.mark_expanded(&ideas);
    step(ops);

    // Move a note out of it into another folder.
    ops.move_entry(&draft, &archive.join("черновик.md"))
        .unwrap();
    step(ops);

    // Duplicate a whole folder next to the root, contents included.
    let copy = root.join("Идеи копия");
    ops.copy_entry(&ideas, &copy).unwrap();
    step(ops);

    // Rename a note in place.
    ops.move_entry(&ideas.join("черновик 2.md"), &ideas.join("черновик 3.md"))
        .unwrap();
    step(ops);

    // Copy a subfolder into the copy.
    ops.copy_entry(&projects.join("вложенная"), &copy.join("вложенная"))
        .unwrap();
    step(ops);

    // Trash a note, then delete a whole folder for good.
    assert!(ops
        .remove_entry(&root.join("b.md"), false, true)
        .unwrap()
        .is_some());
    step(ops);
    assert!(ops.remove_entry(&copy, true, false).unwrap().is_none());
    step(ops);

    // Move a note up into the root, then recreate the trashed name.
    ops.move_entry(&archive.join("старый.md"), &root.join("старый.md"))
        .unwrap();
    step(ops);
    ops.create_note(root, "b").unwrap();
    step(ops);

    // A folder that sorts between the existing root entries.
    ops.create_folder(root, "Заметки").unwrap();
    step(ops);
}

/// Run the sequence on `root`; `incremental` compares against a fresh scan
/// after every step, otherwise the tree is rebuilt by a rescan after each one.
fn run(root: &Path, incremental: bool) -> Snapshot {
    let mut ops = VaultOps::default();
    ops.set_vault(root);
    ops.mark_expanded(&root.join("Проекты"));
    sequence(&mut ops, root, &mut |ops| {
        if incremental {
            let fresh = vault::scan(root);
            let live = ops.vault().expect("vault open");
            assert_eq!(
                shape_of(live),
                shape_of(&fresh),
                "tree drifted from the disk after a point update"
            );
            assert_eq!(
                (live.notes, live.folders),
                (fresh.notes, fresh.folders),
                "counts drifted from the disk after a point update"
            );
        } else {
            ops.refresh();
        }
    });
    snapshot(&ops, root)
}

// --- snapshots ---------------------------------------------------------

/// Everything the sidebar can observe: the ordered tree, the counts and the
/// expanded folders, all relative to the vault root so two roots compare.
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    shape: Vec<(String, String, bool)>,
    notes: usize,
    folders: usize,
    expanded: Vec<String>,
}

fn snapshot(ops: &VaultOps, root: &Path) -> Snapshot {
    let mut expanded: Vec<String> = ops
        .expanded()
        .iter()
        .map(|path| relative(path, root))
        .collect();
    expanded.sort();
    let vault = ops.vault().expect("vault open");
    Snapshot {
        shape: shape_of(vault),
        notes: vault.notes,
        folders: vault.folders,
        expanded,
    }
}

fn shape_of(vault: &Vault) -> Vec<(String, String, bool)> {
    fn walk(nodes: &[Node], root: &Path, out: &mut Vec<(String, String, bool)>) {
        for node in nodes {
            out.push((relative(&node.path, root), node.name.clone(), node.is_dir));
            walk(&node.children, root, out);
        }
    }
    let mut out = Vec::new();
    walk(&vault.children, &vault.root, &mut out);
    out
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

// --- fixtures ----------------------------------------------------------

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mdpad-point-update-{tag}-{stamp}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A vault with notes at the root, nested folders, a non-note file, a hidden
/// file and folders the scan skips (`.obsidian/`, `.trash/`).
fn build_vault(root: &Path) {
    fs::create_dir_all(root.join("Проекты/вложенная")).unwrap();
    fs::create_dir_all(root.join("Архив")).unwrap();
    fs::create_dir_all(root.join("assets")).unwrap();
    fs::create_dir_all(root.join(".obsidian")).unwrap();
    fs::create_dir_all(root.join(".trash")).unwrap();

    fs::write(root.join("a.md"), "# a").unwrap();
    fs::write(root.join("b.md"), "# b").unwrap();
    fs::write(root.join("Проекты/план.md"), "# план").unwrap();
    fs::write(root.join("Проекты/.скрытая.md"), "# скрытая").unwrap();
    fs::write(root.join("Проекты/вложенная/внутри.md"), "# внутри").unwrap();
    fs::write(root.join("Архив/старый.md"), "# старый").unwrap();
    fs::write(root.join("assets/data.json"), "{}").unwrap();
    fs::write(root.join("assets/картинка.png"), b"\x89PNG").unwrap();
    fs::write(root.join(".obsidian/app.json"), "{}").unwrap();
    fs::write(root.join(".trash/удалённая.md"), "# в корзине").unwrap();
}
