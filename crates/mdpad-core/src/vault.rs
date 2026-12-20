use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const NOTE_EXTENSIONS: [&str; 4] = ["md", "markdown", "mdown", "txt"];
const SKIP_DIRS: [&str; 8] = [
    ".git",
    ".obsidian",
    ".trash",
    "node_modules",
    "target",
    "dist",
    "build",
    "venv",
];
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub path: PathBuf,
    /// Display name: folders as-is, notes without their extension.
    pub name: String,
    pub is_dir: bool,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vault {
    pub root: PathBuf,
    pub children: Vec<Node>,
    pub notes: usize,
    pub folders: usize,
}

impl Vault {
    /// Title shown in the sidebar header.
    pub fn title(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.to_string_lossy().into_owned())
    }

    pub fn all_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        collect_dirs(&self.children, &mut dirs);
        dirs
    }

    /// Resolve a wikilink target (`[[Note]]`, `[[folder/Note]]`, `[[Note#Heading]]`)
    /// to a note path inside this vault.
    pub fn find_note_by_wikilink(&self, target: &str) -> Option<PathBuf> {
        let raw = target.split('#').next().unwrap_or(target).trim();
        if raw.is_empty() {
            return None;
        }
        let normalized = raw.replace('\\', "/");
        let without_ext = normalized
            .strip_suffix(".md")
            .or_else(|| normalized.strip_suffix(".markdown"))
            .unwrap_or(&normalized);
        let rel_target = without_ext.to_ascii_lowercase();
        let stem_target = Path::new(without_ext)
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_else(|| rel_target.clone());

        fn walk(
            nodes: &[Node],
            root: &Path,
            rel_target: &str,
            stem_target: &str,
            has_slash: bool,
        ) -> Option<PathBuf> {
            for node in nodes {
                if node.is_dir {
                    if let Some(found) =
                        walk(&node.children, root, rel_target, stem_target, has_slash)
                    {
                        return Some(found);
                    }
                    continue;
                }
                if has_slash {
                    if let Ok(rel) = node.path.strip_prefix(root) {
                        let rel_str = rel.to_string_lossy().replace('\\', "/");
                        let rel_no_ext = rel_str
                            .strip_suffix(".md")
                            .or_else(|| rel_str.strip_suffix(".markdown"))
                            .unwrap_or(&rel_str);
                        if rel_no_ext.to_ascii_lowercase() == rel_target {
                            return Some(node.path.clone());
                        }
                    }
                } else if node.name.to_ascii_lowercase() == stem_target {
                    return Some(node.path.clone());
                }
            }
            None
        }

        let has_slash = normalized.contains('/');
        walk(
            &self.children,
            &self.root,
            &rel_target,
            &stem_target,
            has_slash,
        )
        .or_else(|| {
            if has_slash {
                walk(&self.children, &self.root, &rel_target, &stem_target, false)
            } else {
                None
            }
        })
    }

    /// Add the node for `path`, read from disk, to its parent in the tree.
    ///
    /// The focused alternative to `scan` after a create, copy or paste: only
    /// the new subtree is read, the rest of the tree is left alone. Returns
    /// `false` when the result would be a guess — `path` outside the vault,
    /// not a visible node, already listed, or its parent missing from the
    /// tree — and the caller is expected to rescan instead.
    pub fn insert_subtree(&mut self, path: &Path) -> bool {
        let Some(names) = relative_components(&self.root, path) else {
            return false;
        };
        if names.is_empty() {
            return false;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        if !self.has_dir(parent) || self.find(path).is_some() {
            return false;
        }
        let Some((node, notes, folders)) = node_from_path(path, names.len() - 1) else {
            return false;
        };
        self.attach(parent, node, notes, folders)
    }

    /// Drop the node for `path` and everything under it.
    ///
    /// `false` means the tree never listed `path` (or listed it under another
    /// parent); the counts are then unchanged, but the caller should rescan
    /// rather than trust a tree that disagrees with the disk.
    pub fn remove_subtree(&mut self, path: &Path) -> bool {
        let Some(names) = relative_components(&self.root, path) else {
            return false;
        };
        if names.is_empty() {
            return false;
        }
        let Some(children) = children_mut(&mut self.children, &names[..names.len() - 1]) else {
            return false;
        };
        let Some(index) = children.iter().position(|node| node.path == path) else {
            return false;
        };
        let node = children.remove(index);
        let (notes, folders) = count_node(&node);
        self.notes = self.notes.saturating_sub(notes);
        self.folders = self.folders.saturating_sub(folders);
        true
    }

    /// Follow a rename or a move: `from` leaves the tree, `to` is read from
    /// disk and takes its place.
    ///
    /// Everything that could make the edit a guess (a target outside the
    /// vault, an invisible name, a target that already exists, a parent that
    /// is not in the tree) is checked before `from` is removed, so `false`
    /// normally leaves the tree untouched — and the caller rescans anyway.
    pub fn rename_subtree(&mut self, from: &Path, to: &Path) -> bool {
        let Some(names) = relative_components(&self.root, to) else {
            return false;
        };
        if names.is_empty() {
            return false;
        }
        let Some(parent) = to.parent() else {
            return false;
        };
        if !self.has_dir(parent) || self.find(to).is_some() {
            return false;
        }
        let Some((node, notes, folders)) = node_from_path(to, names.len() - 1) else {
            return false;
        };
        if !self.remove_subtree(from) {
            return false;
        }
        self.attach(parent, node, notes, folders)
    }

    /// Push `node` into `parent`'s children, keeping the scan's order, and add
    /// its counts.
    fn attach(&mut self, parent: &Path, node: Node, notes: usize, folders: usize) -> bool {
        let Some(names) = relative_components(&self.root, parent) else {
            return false;
        };
        let Some(children) = children_mut(&mut self.children, &names) else {
            return false;
        };
        children.push(node);
        sort_nodes(children);
        self.notes += notes;
        self.folders += folders;
        true
    }

    fn find(&self, path: &Path) -> Option<&Node> {
        let names = relative_components(&self.root, path)?;
        find_node(&self.children, &names)
    }

    /// True for the vault root and for every folder the tree lists.
    fn has_dir(&self, path: &Path) -> bool {
        path == self.root || self.find(path).is_some_and(|node| node.is_dir)
    }

    /// Whether the tree lists `path` as a folder (`Some(true)`) or as a note
    /// (`Some(false)`); `None` when `path` is not in the tree.
    ///
    /// The watcher needs this to tell "the note's bytes changed" (the tree
    /// already agrees, nothing to do) from "something appeared or vanished".
    pub fn kind_at(&self, path: &Path) -> Option<bool> {
        self.find(path).map(|node| node.is_dir)
    }
}

/// `path`'s components below `root`; empty for the root itself, `None` for
/// anything outside it.
///
/// Resolving these one level at a time is what keeps a point update off the
/// rest of the tree: only the ancestors of the touched path are visited.
fn relative_components(root: &Path, path: &Path) -> Option<Vec<OsString>> {
    let relative = path.strip_prefix(root).ok()?;
    Some(
        relative
            .components()
            .map(|component| component.as_os_str().to_owned())
            .collect(),
    )
}

fn find_node<'a>(nodes: &'a [Node], names: &[OsString]) -> Option<&'a Node> {
    let (first, rest) = names.split_first()?;
    let node = nodes
        .iter()
        .find(|node| node.path.file_name() == Some(first.as_os_str()))?;
    if rest.is_empty() {
        Some(node)
    } else if node.is_dir {
        find_node(&node.children, rest)
    } else {
        None
    }
}

/// The children list of the folder named by `names` (`[]` is the vault root),
/// `None` when the tree does not list it.
fn children_mut<'a>(nodes: &'a mut Vec<Node>, names: &[OsString]) -> Option<&'a mut Vec<Node>> {
    let Some((first, rest)) = names.split_first() else {
        return Some(nodes);
    };
    let node = nodes
        .iter_mut()
        .find(|node| node.is_dir && node.path.file_name() == Some(first.as_os_str()))?;
    children_mut(&mut node.children, rest)
}

fn sort_nodes(nodes: &mut [Node]) {
    nodes.sort_by_cached_key(|node| (!node.is_dir, node.name.to_lowercase(), node.name.clone()));
}

/// Notes and folders held by `node`, including the node itself.
fn count_node(node: &Node) -> (usize, usize) {
    if !node.is_dir {
        return (1, 0);
    }
    let mut notes = 0;
    let mut folders = 1;
    count_children(&node.children, &mut notes, &mut folders);
    (notes, folders)
}

fn count_children(nodes: &[Node], notes: &mut usize, folders: &mut usize) {
    for node in nodes {
        if node.is_dir {
            *folders += 1;
            count_children(&node.children, notes, folders);
        } else {
            *notes += 1;
        }
    }
}

/// One node read from disk the way `read_dir` would build it, with the counts
/// of everything inside it.
fn node_from_path(path: &Path, depth: usize) -> Option<(Node, usize, usize)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    if file_name.starts_with('.') {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    if meta.is_dir() {
        if SKIP_DIRS.contains(&file_name.as_str()) {
            return None;
        }
        let mut notes = 0;
        let mut folders = 1;
        let children = read_dir(path, depth + 1, &mut notes, &mut folders);
        Some((
            Node {
                path: path.to_path_buf(),
                name: file_name,
                is_dir: true,
                children,
            },
            notes,
            folders,
        ))
    } else if meta.is_file() && is_note(path) {
        Some((
            Node {
                path: path.to_path_buf(),
                name: strip_extension(&file_name),
                is_dir: false,
                children: Vec::new(),
            },
            1,
            0,
        ))
    } else {
        None
    }
}

fn collect_dirs(nodes: &[Node], dirs: &mut Vec<PathBuf>) {
    for node in nodes {
        if node.is_dir {
            dirs.push(node.path.clone());
            collect_dirs(&node.children, dirs);
        }
    }
}

pub fn scan(root: &Path) -> Vault {
    let mut vault = Vault {
        root: root.to_path_buf(),
        ..Default::default()
    };
    vault.children = read_dir(root, 0, &mut vault.notes, &mut vault.folders);
    vault
}

fn read_dir(dir: &Path, depth: usize, notes: &mut usize, folders: &mut usize) -> Vec<Node> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if meta.is_dir() {
            if SKIP_DIRS.contains(&file_name.as_str()) {
                continue;
            }
            let children = read_dir(&path, depth + 1, notes, folders);
            *folders += 1;
            nodes.push(Node {
                path,
                name: file_name,
                is_dir: true,
                children,
            });
        } else if meta.is_file() && is_note(&path) {
            *notes += 1;
            nodes.push(Node {
                path,
                name: strip_extension(&file_name),
                is_dir: false,
                children: Vec::new(),
            });
        }
    }

    sort_nodes(&mut nodes);
    nodes
}

pub fn is_note(path: &Path) -> bool {
    path.extension()
        .map(|ext| NOTE_EXTENSIONS.contains(&ext.to_string_lossy().to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Whether `path` is a folder (`Some(true)`) or a file (`Some(false)`) right
/// now; `None` when nothing is there.
pub fn kind(path: &Path) -> Option<bool> {
    fs::metadata(path).ok().map(|meta| meta.is_dir())
}

/// Whether a change to `path` could change what `scan(root)` lists, judging
/// by the name alone — the path does not have to exist any more.
///
/// This is the watcher's first filter, and it is pure on purpose: it runs on
/// notify's event thread, where a `stat` per event would be I/O in the middle
/// of an inotify read loop. It drops every name `read_dir` skips — dot-prefixed
/// entries (`.git`, `.obsidian`, `.trash` and our own `.<name>.tmp` files), the
/// `SKIP_DIRS` folders, and anything deeper than `MAX_DEPTH` — plus every path
/// outside the vault.
///
/// What survives is either a note or a folder as far as the name can tell;
/// whether the path is really one of those is decided by a `stat` in
/// `VaultOps::apply_external`, which is also where a stray `data.json` becomes
/// a no-op instead of a rescan.
pub fn affects_tree(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut names = Vec::new();
    for component in relative.components() {
        match component {
            // `.`/`..` do not name an entry, so the scan would never build a
            // node from such a path; one level of `names.len()` per component
            // is the same depth the scan recurses to.
            std::path::Component::Normal(name) => names.push(name.to_os_string()),
            _ => return false,
        }
    }
    if names.is_empty() || names.len() > MAX_DEPTH + 1 {
        return false;
    }
    names.iter().all(|name| {
        let name = name.to_string_lossy();
        !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref())
    })
}

fn strip_extension(file_name: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, ext))
            if NOTE_EXTENSIONS.contains(&ext.to_lowercase().as_str()) && !stem.is_empty() =>
        {
            stem.to_owned()
        }
        _ => file_name.to_owned(),
    }
}

/// Returns `base` or the first free `base 2`, `base 3`, … directory in `dir`.
pub fn unique_dir_path(dir: &Path, base: &str) -> PathBuf {
    let first = dir.join(base);
    if !first.exists() {
        return first;
    }
    for index in 2..=999 {
        let candidate = dir.join(format!("{base} {index}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{base} {}", std::process::id()))
}

/// Returns `base.md` or the first free `base 2.md`, `base 3.md`, … in `dir`.
pub fn unique_note_path(dir: &Path, base: &str) -> PathBuf {
    let first = dir.join(format!("{base}.md"));
    if !first.exists() {
        return first;
    }
    for index in 2..=999 {
        let candidate = dir.join(format!("{base} {index}.md"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{base} {}.md", std::process::id()))
}

/// `<root>/.trash` — deleted notes land here instead of disappearing.
pub fn trash_dir(root: &Path) -> PathBuf {
    root.join(".trash")
}

/// Move `path` into the vault trash and return its new location.
///
/// The relative path is kept (`Проекты/план.md` → `.trash/Проекты/план.md`);
/// a name that is already taken gets a ` 2`, ` 3`, … suffix.
pub fn move_to_trash(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    let relative = match path.strip_prefix(root) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_path_buf(),
        _ => PathBuf::from(path.file_name().unwrap_or_default()),
    };
    let target = free_path(&trash_dir(root).join(relative));
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// `path` if free, otherwise `name 2.ext`, `name 3.ext`, …
fn free_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_owned(), format!(".{extension}")),
        _ => (name, String::new()),
    };
    for index in 2..=999 {
        let candidate = parent.join(format!("{stem} {index}{extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem} {}{extension}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mdpad-vault-{tag}-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_notes_and_folders() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("Проекты")).unwrap();
        fs::write(root.join("b.md"), "# b").unwrap();
        fs::write(root.join("a.markdown"), "# a").unwrap();
        fs::write(root.join("Проекты/план.md"), "# план").unwrap();
        fs::write(root.join("data.json"), "{}").unwrap();
        fs::create_dir_all(root.join(".obsidian")).unwrap();
        fs::write(root.join(".obsidian/app.json"), "{}").unwrap();

        let vault = scan(&root);
        assert_eq!(vault.notes, 3);
        assert_eq!(vault.folders, 1);
        assert_eq!(vault.children.len(), 3);
        assert!(vault.children[0].is_dir, "folders come first");
        assert_eq!(vault.children[0].name, "Проекты");
        assert_eq!(vault.children[1].name, "a");
        assert_eq!(vault.children[2].name, "b");
        assert_eq!(vault.children[0].children.len(), 1);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn strips_note_extensions_only() {
        assert_eq!(strip_extension("заметка.md"), "заметка");
        assert_eq!(strip_extension("archive.tar"), "archive.tar");
        assert_eq!(strip_extension(".hidden"), ".hidden");
        assert!(is_note(Path::new("a.MD")));
        assert!(!is_note(Path::new("a.png")));
    }

    #[test]
    fn trashes_notes_keeping_their_folder() {
        let root = temp_dir("trash");
        fs::create_dir_all(root.join("Проекты")).unwrap();
        let note = root.join("Проекты/план.md");
        fs::write(&note, "# план").unwrap();

        let trashed = move_to_trash(&root, &note).unwrap();
        assert_eq!(trashed, root.join(".trash/Проекты/план.md"));
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "# план");
        assert!(!note.exists());

        // The tree ignores the trash, and a second delete does not clobber the first.
        fs::write(&note, "# план 2").unwrap();
        let second = move_to_trash(&root, &note).unwrap();
        assert_eq!(second, root.join(".trash/Проекты/план 2.md"));
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "# план");

        let vault = scan(&root);
        assert_eq!(vault.notes, 0, "everything was trashed");
        assert!(!vault.all_dirs().iter().any(|dir| dir.ends_with(".trash")));

        fs::write(root.join("живая.md"), "# живая").unwrap();
        let vault = scan(&root);
        assert_eq!(vault.notes, 1, "only live notes are listed");
        assert!(!vault.all_dirs().iter().any(|dir| dir.ends_with(".trash")));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn picks_free_file_name() {
        let root = temp_dir("unique");
        assert_eq!(unique_note_path(&root, "Заметка"), root.join("Заметка.md"));
        fs::write(root.join("Заметка.md"), "").unwrap();
        assert_eq!(
            unique_note_path(&root, "Заметка"),
            root.join("Заметка 2.md")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_watcher_filter_keeps_what_the_scan_can_list() {
        let root = Path::new("/vault");
        for path in [
            "/vault/note.md",
            "/vault/note.MD",
            "/vault/Проекты/план.md",
            "/vault/Проекты",
            // A folder is allowed a dot in its name; whether this is really
            // one is a `stat` in `VaultOps::apply_external`.
            "/vault/v1.2/план.md",
        ] {
            assert!(
                affects_tree(root, Path::new(path)),
                "{path} is worth a look"
            );
        }
        for path in [
            "/vault",
            "/vault/.trash/note.md",
            "/vault/.git/index",
            // Our own atomic write: the temp file is hidden on purpose, so a
            // save of the open note never shows up as a new entry.
            "/vault/.note.md.tmp",
            "/vault/.obsidian/workspace.json",
            "/vault/target/debug/x.md",
            "/vault/node_modules/a/b.md",
            "/vault/dist/index.html",
            "/other/note.md",
        ] {
            assert!(
                !affects_tree(root, Path::new(path)),
                "{path} cannot change the tree"
            );
        }
    }

    #[test]
    fn the_watcher_filter_stops_at_the_scan_depth_limit() {
        let root = Path::new("/vault");
        let mut deepest = root.to_path_buf();
        for _ in 0..MAX_DEPTH {
            deepest.push("папка");
        }
        deepest.push("note.md");
        assert!(affects_tree(root, &deepest), "the deepest listed level");

        let mut too_deep = root.to_path_buf();
        for _ in 0..=MAX_DEPTH {
            too_deep.push("папка");
        }
        too_deep.push("note.md");
        assert!(!affects_tree(root, &too_deep), "one level past MAX_DEPTH");
    }
}
