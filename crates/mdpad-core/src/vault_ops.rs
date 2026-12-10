//! Vault state and the file operations that keep it consistent.
//!
//! `MdPad` used to own the vault tree, the open note's path, the set of
//! expanded folders and the sidebar clipboard, plus the three almost identical
//! copies of "the open note moved, update its path". They change together, so
//! they live here; `MdPad` keeps the dialogs, the confirmation prompts, the
//! toasts and the document buffer.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::fsx;
use crate::vault::{self, Vault};

/// A note or folder put on the sidebar's internal clipboard.
#[derive(Clone, Debug)]
pub struct NodeClipboard {
    pub path: PathBuf,
    pub cut: bool,
}

/// Vault tree + the open note's path + expanded folders + sidebar clipboard.
#[derive(Default)]
pub struct VaultOps {
    vault: Option<Vault>,
    path: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    clipboard: Option<NodeClipboard>,
    /// Links the last folder copy left out, so the caller can mention them.
    copy_skipped: Vec<PathBuf>,
}

impl VaultOps {
    pub fn new(vault: Option<Vault>, path: Option<PathBuf>) -> Self {
        Self {
            vault,
            path,
            ..Self::default()
        }
    }

    pub fn vault(&self) -> Option<&Vault> {
        self.vault.as_ref()
    }

    /// Path of the note the editor has open, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Owned copy of `path`, for callers that need it across a borrow.
    pub fn path_buf(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }

    pub fn expanded(&self) -> &HashSet<PathBuf> {
        &self.expanded
    }

    pub fn expanded_mut(&mut self) -> &mut HashSet<PathBuf> {
        &mut self.expanded
    }

    pub fn toggle_expanded(&mut self, path: PathBuf) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
    }

    pub fn clipboard(&self) -> Option<&NodeClipboard> {
        self.clipboard.as_ref()
    }

    /// Symlinks the last [`VaultOps::copy_entry`] left out of the copy.
    ///
    /// Empty after a copy without links and after a failed copy. The caller
    /// keeps the tree consistent either way; this is only for the message.
    pub fn last_copy_skipped(&self) -> &[PathBuf] {
        &self.copy_skipped
    }

    /// Take the sidebar clipboard, leaving it empty.
    pub fn take_clipboard(&mut self) -> Option<NodeClipboard> {
        self.clipboard.take()
    }

    /// Put a note or folder on the sidebar's internal clipboard.
    pub fn yank(&mut self, path: PathBuf, cut: bool) {
        self.clipboard = Some(NodeClipboard { path, cut });
    }

    /// Switch the vault to `root`: rescan it and collapse every folder.
    pub fn set_vault(&mut self, root: &Path) {
        self.expanded.clear();
        self.vault = Some(vault::scan(root));
    }

    /// Rescan the current vault; a no-op when none is open.
    pub fn refresh(&mut self) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            return;
        };
        self.vault = Some(vault::scan(&root));
    }

    /// True when `path` lies inside the open vault.
    pub fn contains(&self, path: &Path) -> bool {
        self.vault
            .as_ref()
            .is_some_and(|vault| path.starts_with(&vault.root))
    }

    /// Point the open note at its new location after `source` moved to
    /// `target`.
    ///
    /// Move, paste and rename all need this: the path has to follow the file,
    /// otherwise autosave fires a conflict against the old path. Returns true
    /// when the open note was part of the moved subtree.
    pub fn remap_path(&mut self, source: &Path, target: &Path) -> bool {
        let Some(current) = self.path.as_ref() else {
            return false;
        };
        let Some(moved) = remapped_path(current, source, target) else {
            return false;
        };
        self.path = Some(moved);
        true
    }

    /// Move the expanded folders along with a moved or renamed subtree.
    pub fn remap_expanded(&mut self, source: &Path, target: &Path) {
        let expanded = std::mem::take(&mut self.expanded);
        self.expanded = expanded
            .into_iter()
            .map(|path| {
                if path == source {
                    target.to_path_buf()
                } else if let Ok(relative) = path.strip_prefix(source) {
                    target.join(relative)
                } else {
                    path
                }
            })
            .collect();
    }

    /// Drop a deleted subtree from the expanded folders.
    pub fn forget_expanded(&mut self, path: &Path) {
        let expanded = std::mem::take(&mut self.expanded);
        self.expanded = expanded
            .into_iter()
            .filter(|expanded| expanded != path && !expanded.starts_with(path))
            .collect();
    }

    /// Mark a folder expanded, as after creating it.
    pub fn mark_expanded(&mut self, path: &Path) {
        self.expanded.insert(path.to_path_buf());
    }

    /// Place `path` in the tree after it appeared on disk.
    ///
    /// A point update; when the tree cannot place it without guessing — the
    /// path is outside the vault, invisible to the scan, already listed, or
    /// its parent is not in the tree — the whole vault is rescanned instead.
    fn inserted(&mut self, path: &Path) {
        let placed = self
            .vault
            .as_mut()
            .is_some_and(|vault| vault.insert_subtree(path));
        if !placed {
            self.refresh();
        }
    }

    /// Drop `path` from the tree after it left the disk.
    fn removed(&mut self, path: &Path) {
        self.forget_expanded(path);
        let dropped = self
            .vault
            .as_mut()
            .is_some_and(|vault| vault.remove_subtree(path));
        if !dropped {
            self.refresh();
        }
    }

    /// Follow a completed rename or move through the tree and the expanded
    /// folders.
    fn renamed(&mut self, source: &Path, target: &Path) {
        self.remap_expanded(source, target);
        let followed = self
            .vault
            .as_mut()
            .is_some_and(|vault| vault.rename_subtree(source, target));
        if !followed {
            self.refresh();
        }
    }

    /// Bring the tree in line with a batch of paths that changed on disk
    /// outside the application.
    ///
    /// Returns whether the tree changed, so the caller can skip a repaint.
    /// A note whose bytes changed is not a change: the tree lists names, not
    /// contents, so a listed file that is still a file is left alone and the
    /// open buffer is never touched here. Everything else goes through the
    /// same point mutations the file operations use, and every "this would be
    /// a guess" answer (`inserted`/`removed`) falls back to a full rescan,
    /// exactly as an operation does.
    ///
    /// Paths that cannot be part of the tree are ignored even if the caller
    /// did not filter them: outside the vault, hidden or skipped names, and
    /// files that are neither notes nor folders — a `data.json` next to the
    /// notes costs one `stat`, not a rescan.
    pub fn apply_external(&mut self, paths: &[PathBuf]) -> bool {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            return false;
        };
        let mut changed = false;
        for path in paths {
            if !vault::affects_tree(&root, path) {
                continue;
            }
            let known = self.vault.as_ref().and_then(|vault| vault.kind_at(path));
            match (vault::kind(path), known) {
                // Still the same kind of entry: contents changed at most.
                (Some(on_disk), Some(listed)) if on_disk == listed => {}
                // A note became a folder or the other way round: the counts
                // are right neither way, so stop guessing.
                (Some(_), Some(_)) => {
                    self.refresh();
                    changed = true;
                }
                // Appeared, or was replaced by an entry of another kind.
                (Some(on_disk), None) => {
                    if on_disk || vault::is_note(path) {
                        self.inserted(path);
                        changed = true;
                    }
                }
                // Vanished while the tree still lists it.
                (None, Some(_)) => {
                    self.removed(path);
                    changed = true;
                }
                (None, None) => {}
            }
        }
        changed
    }

    /// Rename or move `source` to `target`.
    ///
    /// The caller follows up with `remap_path` so the open note and its stamp
    /// keep pointing at the new location; the tree and the expanded folders
    /// move here. A target that already exists is refused rather than
    /// clobbered, and every failure path rescans.
    pub fn move_entry(&mut self, source: &Path, target: &Path) -> io::Result<()> {
        if target.exists() {
            // The caller's view of the disk is stale: refresh and report.
            self.refresh();
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination already exists",
            ));
        }
        if let Err(error) = fs::rename(source, target) {
            // `rename` is atomic, but a failed operation is exactly when the
            // tree may already disagree with the disk: do not guess.
            self.refresh();
            return Err(error);
        }
        self.renamed(source, target);
        Ok(())
    }

    /// Copy a note or a whole folder to `destination` and add it to the tree.
    ///
    /// Links inside a folder are not followed and not recreated: they are
    /// left out, and [`VaultOps::last_copy_skipped`] lists them so the UI can
    /// say the copy was partial.
    pub fn copy_entry(&mut self, source: &Path, destination: &Path) -> io::Result<()> {
        self.copy_skipped.clear();
        let mut skipped = Vec::new();
        let result = if source.is_dir() {
            crate::copy::copy_dir(source, destination, crate::copy::SymlinkPolicy::Skip)
                .map(|report| skipped = report.skipped)
        } else {
            fs::copy(source, destination).map(|_| ())
        };
        match result {
            Ok(()) => {
                self.copy_skipped = skipped;
                self.inserted(destination);
                Ok(())
            }
            Err(error) => {
                // A folded copy can leave a partial destination behind; a
                // rescan makes the tree match what is really there.
                self.refresh();
                Err(error)
            }
        }
    }

    /// Create an empty note in `dir` and add it to the tree.
    pub fn create_note(&mut self, dir: &Path, base: &str) -> io::Result<PathBuf> {
        let path = vault::unique_note_path(dir, base);
        fsx::write_atomic(&path, "")?;
        self.inserted(&path);
        Ok(path)
    }

    /// Create a folder in `dir`, add it to the tree and expand it.
    pub fn create_folder(&mut self, dir: &Path, base: &str) -> io::Result<PathBuf> {
        let path = vault::unique_dir_path(dir, base);
        fs::create_dir(&path)?;
        self.inserted(&path);
        self.mark_expanded(&path);
        Ok(path)
    }

    /// Delete `path`, into `<vault>/.trash` when `trash` is set; returns the
    /// trash destination when the entry went there.
    ///
    /// The subtree leaves the tree in place; a failure rescans.
    pub fn remove_entry(
        &mut self,
        path: &Path,
        is_dir: bool,
        trash: bool,
    ) -> io::Result<Option<PathBuf>> {
        let result = match (trash, self.vault.as_ref()) {
            (true, Some(vault)) => vault::move_to_trash(&vault.root, path).map(Some),
            _ if is_dir => fs::remove_dir_all(path).map(|()| None),
            _ => fs::remove_file(path).map(|()| None),
        };
        match result {
            Ok(trashed) => {
                self.removed(path);
                Ok(trashed)
            }
            Err(error) => {
                // A recursive delete can stop halfway; keep no stale nodes.
                self.refresh();
                Err(error)
            }
        }
    }
}

/// Where an open note ends up when `source` moves to `target`.
///
/// Covers both "the note itself moved" and "the folder above it moved";
/// `None` means the note is not part of the moved subtree.
fn remapped_path(current: &Path, source: &Path, target: &Path) -> Option<PathBuf> {
    if current == source {
        return Some(target.to_path_buf());
    }
    current
        .strip_prefix(source)
        .ok()
        .map(|rest| target.join(rest))
}

#[cfg(test)]
mod tests {
    use super::{remapped_path, VaultOps};
    use crate::vault;
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mdpad-vault-ops-{tag}-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn remaps_the_open_note_after_a_move_or_rename() {
        let note = Path::new("/vault/a/note.md");
        // Renaming the note itself.
        assert_eq!(
            remapped_path(note, note, Path::new("/vault/a/title.md")),
            Some(PathBuf::from("/vault/a/title.md"))
        );
        // Moving the folder that contains it.
        assert_eq!(
            remapped_path(note, Path::new("/vault/a"), Path::new("/vault/z")),
            Some(PathBuf::from("/vault/z/note.md"))
        );
        // A note outside the moved subtree keeps its path.
        assert_eq!(
            remapped_path(note, Path::new("/vault/b"), Path::new("/vault/c")),
            None
        );
    }

    #[test]
    fn open_note_follows_only_a_move_that_contains_it() {
        let mut ops = VaultOps::new(None, Some(PathBuf::from("/vault/a/note.md")));
        assert!(!ops.remap_path(Path::new("/vault/b"), Path::new("/vault/c")));
        assert_eq!(ops.path(), Some(Path::new("/vault/a/note.md")));
        assert!(ops.remap_path(Path::new("/vault/a"), Path::new("/vault/z")));
        assert_eq!(ops.path(), Some(Path::new("/vault/z/note.md")));
    }

    #[test]
    fn expanded_folders_follow_a_rename_and_drop_on_delete() {
        let mut ops = VaultOps::default();
        ops.expanded_mut().extend(
            ["/vault/a", "/vault/a/nested", "/vault/b"]
                .iter()
                .map(PathBuf::from)
                .collect::<HashSet<_>>(),
        );
        ops.remap_expanded(Path::new("/vault/a"), Path::new("/vault/z"));
        assert!(ops.expanded().contains(Path::new("/vault/z")));
        assert!(ops.expanded().contains(Path::new("/vault/z/nested")));
        assert!(!ops.expanded().contains(Path::new("/vault/a")));
        ops.forget_expanded(Path::new("/vault/z"));
        assert_eq!(ops.expanded().len(), 1);
        assert!(ops.expanded().contains(Path::new("/vault/b")));
    }

    #[test]
    fn folders_are_copied_recursively() {
        let root = std::env::temp_dir().join(format!("mdpad-dir-copy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let source = root.join("source");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("a.md"), "a").unwrap();
        fs::write(source.join("nested/b.md"), "b").unwrap();
        let destination = root.join("copy");
        crate::copy::copy_dir(&source, &destination, crate::copy::SymlinkPolicy::Skip).unwrap();
        assert_eq!(fs::read_to_string(destination.join("a.md")).unwrap(), "a");
        assert_eq!(
            fs::read_to_string(destination.join("nested/b.md")).unwrap(),
            "b"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// What the watcher hands over: the tree keeps matching a fresh scan,
    /// content changes cost nothing, and anything the tree cannot place falls
    /// back to a full rescan.
    #[test]
    fn external_changes_patch_the_tree_like_an_operation() {
        let root = temp_dir("external");
        fs::write(root.join("a.md"), "a").unwrap();
        let mut ops = VaultOps::new(Some(vault::scan(&root)), None);
        assert_eq!(ops.vault().unwrap().notes, 1);

        // A note appeared elsewhere.
        fs::write(root.join("b.md"), "b").unwrap();
        assert!(ops.apply_external(&[root.join("b.md")]));
        assert_eq!(ops.vault().unwrap().notes, 2);

        // A listed note rewritten in place is not a tree change: the open
        // buffer and its stamp are not this function's business.
        fs::write(root.join("a.md"), "a, edited elsewhere").unwrap();
        assert!(!ops.apply_external(&[root.join("a.md")]));
        assert_eq!(ops.vault().unwrap().notes, 2);

        // A file the scan would never list costs a stat, not a rescan.
        fs::write(root.join("data.json"), "{}").unwrap();
        assert!(!ops.apply_external(&[root.join("data.json")]));
        // Hidden paths are refused even when the caller did not filter them.
        fs::write(root.join(".note.md.tmp"), "tmp").unwrap();
        assert!(!ops.apply_external(&[root.join(".note.md.tmp")]));

        // Deleted while the tree still lists it.
        fs::remove_file(root.join("b.md")).unwrap();
        assert!(ops.apply_external(&[root.join("b.md")]));
        assert_eq!(ops.vault().unwrap().notes, 1);

        // A folder arrives with its subtree in one point insert.
        fs::create_dir_all(root.join("Проекты/вложенная")).unwrap();
        fs::write(root.join("Проекты/вложенная/план.md"), "план").unwrap();
        assert!(ops.apply_external(&[root.join("Проекты")]));
        assert_eq!(ops.vault().unwrap().notes, 2);
        assert_eq!(ops.vault().unwrap().folders, 2);
        assert_eq!(ops.vault().unwrap(), &vault::scan(&root));

        // An event for a note whose folder the tree does not list yet (the
        // folder's own event was lost): the point insert cannot place it, so
        // the whole tree is rescanned rather than guessed.
        fs::create_dir_all(root.join("Новая")).unwrap();
        fs::write(root.join("Новая/x.md"), "x").unwrap();
        assert!(ops.apply_external(&[root.join("Новая/x.md")]));
        assert_eq!(ops.vault().unwrap().notes, 3);
        assert_eq!(ops.vault().unwrap(), &vault::scan(&root));

        fs::remove_dir_all(&root).unwrap();
    }
}
