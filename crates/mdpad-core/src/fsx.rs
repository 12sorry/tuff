//! Small filesystem helpers shared by the kernel.
//!
//! Writes go through a hidden sibling temp file plus `rename`, so a crash in
//! the middle of a write leaves the previous contents intact instead of a
//! truncated file. `stamp` is the identity used to notice edits made outside
//! the application.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// Identity of a file on disk: modification time and length.
pub type Stamp = (SystemTime, u64);

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Hidden temporary path next to `path` (`notes/.plan.md.<pid>.<seq>.tmp`).
fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let pid = std::process::id();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.{pid}.{seq}.tmp"))
}

/// Replace `path` with `contents` in one step.
///
/// The bytes are written to a unique temp file in the same directory, synced
/// to disk, and renamed over the target, which is atomic on every filesystem
/// we support.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let temp = temp_path(path);
    let write_and_sync = || -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(contents.as_ref())?;
        file.sync_all()?;
        Ok(())
    };
    if let Err(error) = write_and_sync().and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// Current stamp of `path`, `None` when it cannot be read.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Whether the file changed since `known` was taken.
///
/// A missing file is not reported as changed: the next write simply recreates
/// it, which is what the user asked for by keeping the note open.
pub fn changed_since(path: &Path, known: Option<Stamp>) -> bool {
    match (stamp(path), known) {
        (Some(current), Some(known)) => current != known,
        _ => false,
    }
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
        let dir = std::env::temp_dir().join(format!("mdpad-fsx-{tag}-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_replace_the_target_and_leave_no_temp_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("note.md");
        fs::write(&path, "старое").unwrap();

        write_atomic(&path, "новое").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "новое");

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file left behind: {leftovers:?}");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn creates_missing_parent_directories() {
        let dir = temp_dir("parents");
        let path = dir.join("Проекты/план.md");

        write_atomic(&path, "# план").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# план");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stamp_notices_outside_edits() {
        let dir = temp_dir("stamp");
        let path = dir.join("note.md");
        fs::write(&path, "a").unwrap();

        let known = stamp(&path);
        assert!(known.is_some());
        assert!(!changed_since(&path, known));

        fs::write(&path, "ab").unwrap();
        assert!(changed_since(&path, known));

        // A deleted file is not a conflict: the next save recreates it.
        fs::remove_file(&path).unwrap();
        assert!(!changed_since(&path, known));

        fs::remove_dir_all(&dir).unwrap();
    }
}
