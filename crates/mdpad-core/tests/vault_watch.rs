//! The vault watcher, on a real vault and a real inotify watch.
//!
//! Each test writes to a temporary vault, waits for the kernel to report the
//! change and then applies the batch through the same `VaultOps` call the
//! window uses. The wait is bounded and its failure message says what the
//! watcher did report, so a machine where inotify silently does nothing fails
//! loudly in ten seconds instead of hanging.
//!
//! Nothing here sleeps for a fixed time to "let events arrive": the only
//! fixed interval is the poll of `take_pending` while waiting for a condition,
//! and the condition itself is bounded by `WAIT`.

use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mdpad_core::vault::{self, Vault};
use mdpad_core::vault_ops::VaultOps;
use mdpad_core::watcher::VaultWatcher;

/// Generous upper bound: an event normally lands in ~200 ms (the debounce
/// quiet period). Ten seconds only runs out when the watch does not work.
const WAIT: Duration = Duration::from_secs(10);
/// How often the test looks at what the watcher has queued.
const POLL: Duration = Duration::from_millis(20);

struct TempVault {
    root: PathBuf,
}

impl TempVault {
    fn new(tag: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mdpad-watch-{tag}-{stamp}"));
        fs::create_dir_all(&root).unwrap();
        // notify reports the paths it was given; a canonical root keeps them
        // equal to what `scan` stores whatever `/tmp` is on this machine.
        Self {
            root: fs::canonicalize(&root).unwrap(),
        }
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Apply every batch the watcher reports until `done` holds for the tree,
/// waiting at most [`WAIT`]. Returns the paths the watcher reported.
fn wait_for_tree(
    watcher: &VaultWatcher,
    ops: &mut VaultOps,
    what: &str,
    done: impl Fn(&Vault) -> bool,
) -> Vec<PathBuf> {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        let batch = watcher.take_pending();
        if !batch.is_empty() {
            seen.extend(batch.iter().cloned());
            ops.apply_external(&batch);
        }
        if ops.vault().is_some_and(&done) {
            return seen;
        }
        if Instant::now() >= deadline {
            let tree = ops.vault().map(|vault| (vault.notes, vault.folders));
            panic!(
                "{what} did not reach the tree within {WAIT:?}: \
                 watcher reported {seen:?}, tree holds {tree:?}"
            );
        }
        thread::sleep(POLL);
    }
}

fn start(tag: &str, notes: &[&str]) -> (TempVault, VaultWatcher, VaultOps) {
    let vault_dir = TempVault::new(tag);
    for note in notes {
        fs::write(vault_dir.root.join(note), format!("# {note}")).unwrap();
    }
    let ops = VaultOps::new(Some(vault::scan(&vault_dir.root)), None);
    // Started after the initial scan, so the events it sees are the test's.
    let watcher = VaultWatcher::start(&vault_dir.root).expect("watch the temp vault");
    (vault_dir, watcher, ops)
}

#[test]
fn notes_created_and_deleted_elsewhere_reach_the_tree() {
    let (vault_dir, watcher, mut ops) = start("create", &["first.md"]);
    assert_eq!(ops.vault().unwrap().notes, 1);

    fs::create_dir_all(vault_dir.root.join("Проекты")).unwrap();
    fs::write(vault_dir.root.join("Проекты/план.md"), "# план").unwrap();
    wait_for_tree(&watcher, &mut ops, "a new folder and note", |tree| {
        tree.notes == 2 && tree.folders == 1
    });
    let tree = ops.vault().unwrap();
    assert!(tree.children.iter().any(|node| node.name == "Проекты"));
    assert_eq!(tree, &vault::scan(&vault_dir.root), "tree matches the disk");

    fs::remove_file(vault_dir.root.join("Проекты/план.md")).unwrap();
    wait_for_tree(&watcher, &mut ops, "a note deleted elsewhere", |tree| {
        tree.notes == 1 && tree.folders == 1
    });
    assert_eq!(ops.vault().unwrap(), &vault::scan(&vault_dir.root));
}

/// Our own saves go through `fsx::write_atomic`, which writes a hidden
/// `<name>.tmp` and renames it over the note: the watcher must report the
/// note, never the temporary file, and the note is already listed so the
/// batch is a no-op for a tree that the operation itself updated.
#[test]
fn an_atomic_write_reports_the_note_not_its_temp_file() {
    let (vault_dir, watcher, mut ops) = start("atomic", &[]);
    assert_eq!(ops.vault().unwrap().notes, 0);

    mdpad_core::fsx::write_atomic(&vault_dir.root.join("atomic.md"), "# atomic").unwrap();
    let seen = wait_for_tree(&watcher, &mut ops, "an atomically written note", |tree| {
        tree.notes == 1
    });

    assert!(
        seen.iter().any(|path| path.ends_with("atomic.md")),
        "the note itself was reported: {seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|path| path.to_string_lossy().contains(".atomic.md.tmp")),
        "the hidden temp file must not reach the tree: {seen:?}"
    );
}

/// Junk in the vault — a data file, the trash — never touches the tree. The
/// batch may still arrive (the name filter cannot tell it from a folder), but
/// applying it must report no change and leave the tree identical.
#[test]
fn junk_in_the_vault_is_not_a_tree_change() {
    let (vault_dir, watcher, mut ops) = start("junk", &["note.md"]);
    let before = ops.vault().unwrap().clone();

    fs::create_dir_all(vault::trash_dir(&vault_dir.root)).unwrap();
    fs::write(
        vault::trash_dir(&vault_dir.root).join("старая.md"),
        "# старая",
    )
    .unwrap();
    fs::write(vault_dir.root.join("data.json"), "{}").unwrap();

    let mut reported: Vec<PathBuf> = Vec::new();
    let deadline = Instant::now() + WAIT;
    // Wait for the write to be noticed at all: `data.json` passes the name
    // filter, so a batch is expected; then give the trash a moment to show up
    // as well.
    while Instant::now() < deadline {
        let batch = watcher.take_pending();
        if !batch.is_empty() {
            reported.extend(batch.iter().cloned());
            assert!(
                !ops.apply_external(&batch),
                "nothing in the batch changes the tree: {batch:?}"
            );
            if batch.iter().any(|path| path.ends_with("data.json")) {
                break;
            }
        }
        thread::sleep(POLL);
    }
    assert!(
        reported.iter().any(|path| path.ends_with("data.json")),
        "the watcher should report the data file (as a no-op): {reported:?}"
    );
    assert!(
        !reported
            .iter()
            .any(|path| path.to_string_lossy().contains(".trash")),
        "the trash is filtered out before it reaches the tree: {reported:?}"
    );
    assert_eq!(ops.vault().unwrap(), &before, "the tree did not move");
}
