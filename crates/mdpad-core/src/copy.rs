//! Copying a directory tree without following symlinks.
//!
//! Both call sites copy a tree the user picked: installing a plugin package
//! and duplicating a vault folder. A naive `read_dir` + `path.is_dir()` walk
//! follows links, so `a -> ..` recurses until the path length explodes and a
//! link to `/etc` copies the system outside the source tree. `DirEntry::
//! file_type` reports a link without following it, so a link is always a leaf
//! here: either the copy stops or the link is left out, never traversed.
//!
//! Ordinary trees are copied exactly as before: directories recreated, files
//! copied byte for byte.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Deepest subdirectory a copy descends to, with the source root at 0.
///
/// `vault::MAX_DEPTH` stops the sidebar at 16 levels, so anything deeper would
/// be invisible in the tree anyway; 32 leaves room for a plugin package while
/// still failing a pathological chain before the path gets long.
pub const MAX_COPY_DEPTH: usize = 32;

/// Most directory entries one copy may visit.
///
/// There is no byte cap: a copy is user-initiated, note files are small and a
/// large-but-real vault should still duplicate. The entry cap only stops a
/// tree made to consume time and inodes without bound.
pub const MAX_COPY_ENTRIES: usize = 100_000;

/// What to do with a symlink found inside the source tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymlinkPolicy {
    /// Stop the whole copy and name the link. Used when an incomplete result
    /// would be worse than no result (plugin packages must be self-contained).
    Refuse,
    /// Leave the link out of the destination and report it in
    /// [`CopyReport::skipped`]. Used for vault folders, where one stray link
    /// should not block duplicating the notes around it.
    Skip,
}

/// What a completed copy did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    pub files: usize,
    pub dirs: usize,
    /// Links left out under [`SymlinkPolicy::Skip`], in walk order.
    pub skipped: Vec<PathBuf>,
}

/// Recursively copy `source` into `destination`.
///
/// `destination` is created when missing. Symlinks are never followed: see
/// [`SymlinkPolicy`]. A tree deeper than [`MAX_COPY_DEPTH`] or with more than
/// [`MAX_COPY_ENTRIES`] entries is refused with `InvalidData` instead of
/// walking on. On error a partially written destination is left for the caller
/// to clean up or rescan.
pub fn copy_dir(
    source: &Path,
    destination: &Path,
    policy: SymlinkPolicy,
) -> io::Result<CopyReport> {
    let mut report = CopyReport::default();
    let mut entries = 0;
    copy_level(source, destination, 0, policy, &mut entries, &mut report)?;
    Ok(report)
}

fn copy_level(
    source: &Path,
    destination: &Path,
    depth: usize,
    policy: SymlinkPolicy,
    entries: &mut usize,
    report: &mut CopyReport,
) -> io::Result<()> {
    if depth > MAX_COPY_DEPTH {
        return Err(invalid(format!(
            "папка вложена глубже {MAX_COPY_DEPTH} уровней: {}",
            source.display()
        )));
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if *entries >= MAX_COPY_ENTRIES {
            return Err(invalid(format!(
                "копия содержит больше {MAX_COPY_ENTRIES} файлов и подпапок: {}",
                source.display()
            )));
        }
        *entries += 1;

        let path = entry.path();
        let target = destination.join(entry.file_name());
        // `file_type` is the type stored in the directory entry: unlike
        // `Path::is_dir`, it does not resolve a link.
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            match policy {
                SymlinkPolicy::Refuse => {
                    return Err(invalid(format!(
                        "символическая ссылка {} — копирование отменено",
                        path.display()
                    )));
                }
                SymlinkPolicy::Skip => {
                    report.skipped.push(path);
                    continue;
                }
            }
        }
        if file_type.is_dir() {
            copy_level(&path, &target, depth + 1, policy, entries, report)?;
            report.dirs += 1;
        } else if file_type.is_file() {
            fs::copy(&path, &target)?;
            report.files += 1;
        } else {
            // A FIFO, socket or device used to reach `fs::copy` and fail
            // there; refuse it by name instead of blocking on a FIFO.
            return Err(invalid(format!("не файл и не папка: {}", path.display())));
        }
    }
    Ok(())
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
