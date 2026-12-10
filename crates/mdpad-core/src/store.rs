use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::theme::ThemeKind;

/// Bumped when the draft layout changes in a way readers must know about.
///
/// `2`: compact JSON, and `saved` is left out when it can be derived (see
/// [`DraftFile`]). Version `1` and version `0` drafts still load: serde fills
/// the missing fields from [`Draft::default`].
pub const DRAFT_VERSION: u32 = 2;

/// Minimum spacing between two draft writes while the buffer keeps changing.
///
/// This is also the worst-case window in which typed text exists only in
/// memory: a deferred change is flushed by a timer after this interval.
pub const DRAFT_WRITE_INTERVAL: Duration = Duration::from_millis(250);

/// Ceiling for a change that the interval alone would keep postponing.
pub const DRAFT_WRITE_MAX_DELAY: Duration = Duration::from_millis(1000);

/// Whether a pending draft change should be written now.
///
/// `pending` is when the oldest change that is not on disk yet happened, `last`
/// when the draft file was last written. The gate is a pure function of its
/// arguments, so the policy is testable without a clock, a file or a UI:
///
/// * at most one write per [`DRAFT_WRITE_INTERVAL`] — a burst of keystrokes
///   costs one atomic write per interval, not one per character;
/// * a change is never held longer than [`DRAFT_WRITE_MAX_DELAY`].
pub fn draft_write_due(now: Instant, pending: Instant, last: Option<Instant>) -> bool {
    let spaced =
        last.is_none_or(|last| now.saturating_duration_since(last) >= DRAFT_WRITE_INTERVAL);
    let overdue = now.saturating_duration_since(pending) >= DRAFT_WRITE_MAX_DELAY;
    spaced || overdue
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    Edit,
    #[default]
    Split,
    Preview,
}

impl ViewMode {
    pub fn shows_editor(self) -> bool {
        !matches!(self, ViewMode::Preview)
    }

    pub fn shows_preview(self) -> bool {
        !matches!(self, ViewMode::Edit)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Draft {
    /// Format version; `0` for drafts written before it was introduced.
    pub version: u32,
    pub content: String,
    /// Text the buffer had at the last save. Written only when it differs from
    /// `content`: equal copies are the common case and the second one is dead
    /// weight, but a draft restored after a crash must keep the difference or
    /// the edits read as already saved and never reach the note.
    pub saved: String,
    pub name: String,
    pub path: Option<String>,
    pub mode: ViewMode,
    pub theme: ThemeKind,
    pub vault: Option<String>,
    pub sidebar_open: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            version: DRAFT_VERSION,
            content: String::new(),
            saved: String::new(),
            name: "untitled.md".to_owned(),
            path: None,
            mode: ViewMode::Split,
            theme: ThemeKind::Light,
            vault: None,
            sidebar_open: true,
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("mdpad")
}

pub fn draft_path() -> PathBuf {
    data_dir().join("draft.json")
}

/// The on-disk shape of a draft.
///
/// `saved` is omitted when it equals `content`, which halves the file: a
/// 200 KiB note used to be stored twice. A draft with unsaved edits keeps both
/// copies, so a restart still knows the note on disk is behind. Everything else is written as
/// it is, in compact JSON — the file is machine state, not something to read.
#[derive(Serialize)]
struct DraftFile<'a> {
    version: u32,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved: Option<&'a str>,
    name: &'a str,
    path: &'a Option<String>,
    mode: ViewMode,
    theme: ThemeKind,
    vault: &'a Option<String>,
    sidebar_open: bool,
}

impl Draft {
    fn keep_saved(&self) -> bool {
        // Independent of `path`: a file-backed draft with unsaved edits has to
        // remember them, otherwise the restart looks clean and autosave never
        // writes the restored text to the note.
        self.saved != self.content
    }

    /// Refresh `self` from `other`, keeping the allocations it already holds.
    ///
    /// The writer keeps one pending draft and overwrites it on every change; a
    /// `clone` would allocate and free a fresh 400 KiB (content + saved) for
    /// every keystroke, while `String::clone_from` reuses the capacity and
    /// costs one memcpy.
    fn copy_from(&mut self, other: &Self) {
        self.version = other.version;
        self.content.clone_from(&other.content);
        self.saved.clone_from(&other.saved);
        self.name.clone_from(&other.name);
        copy_option(&mut self.path, &other.path);
        self.mode = other.mode;
        self.theme = other.theme;
        copy_option(&mut self.vault, &other.vault);
        self.sidebar_open = other.sidebar_open;
    }

    /// The draft as it goes to the file: one compact JSON object.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    /// Load the draft, moving an unparsable file aside first.
    ///
    /// A corrupt draft is renamed to `draft.json.corrupt-<unix>` rather than
    /// silently dropped and overwritten by the next save.
    pub fn load() -> Option<Self> {
        let path = draft_path();
        let raw = fs::read_to_string(&path).ok()?;
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut draft) => {
                if draft.version == 0 {
                    draft.version = DRAFT_VERSION;
                }
                Some(draft)
            }
            Err(_) => {
                let _ = fs::rename(&path, corrupt_path());
                None
            }
        }
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&draft_path())
    }

    /// Write the draft to `path` instead of the default [`draft_path`].
    ///
    /// [`DraftWriter`] resolves its path once, at startup, and writes there for
    /// the rest of the process: a flush at teardown must land in the file the
    /// session actually read, not wherever `XDG_DATA_HOME` points by then.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let json = self.to_json().map_err(io::Error::other)?;
        crate::fsx::write_atomic(path, json)
    }
}

impl Serialize for Draft {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DraftFile {
            version: self.version,
            content: &self.content,
            saved: self.keep_saved().then_some(self.saved.as_str()),
            name: &self.name,
            path: &self.path,
            mode: self.mode,
            theme: self.theme,
            vault: &self.vault,
            sidebar_open: self.sidebar_open,
        }
        .serialize(serializer)
    }
}

/// Read side of [`DraftFile`]: every field optional so version 0/1 files and
/// hand-edited drafts still load.
#[derive(Deserialize)]
#[serde(default)]
struct DraftIn {
    version: u32,
    content: String,
    saved: Option<String>,
    name: String,
    path: Option<String>,
    mode: ViewMode,
    theme: ThemeKind,
    vault: Option<String>,
    sidebar_open: bool,
}

impl Default for DraftIn {
    fn default() -> Self {
        let draft = Draft::default();
        Self {
            // A draft with no `version` was written before the field existed.
            version: 0,
            content: draft.content,
            saved: None,
            name: draft.name,
            path: draft.path,
            mode: draft.mode,
            theme: draft.theme,
            vault: draft.vault,
            sidebar_open: draft.sidebar_open,
        }
    }
}

impl<'de> Deserialize<'de> for Draft {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let draft = DraftIn::deserialize(deserializer).map_err(D::Error::custom)?;
        // An omitted `saved` always meant "same as content": either it was
        // derivable when written, or the reader predates the field.
        let saved = draft.saved.unwrap_or_else(|| draft.content.clone());
        Ok(Self {
            version: draft.version,
            content: draft.content,
            saved,
            name: draft.name,
            path: draft.path,
            mode: draft.mode,
            theme: draft.theme,
            vault: draft.vault,
            sidebar_open: draft.sidebar_open,
        })
    }
}

/// `Option<String>::clone_from` without reallocating the destination.
fn copy_option(target: &mut Option<String>, source: &Option<String>) {
    match (target.as_mut(), source.as_ref()) {
        (Some(mine), Some(theirs)) => mine.clone_from(theirs),
        _ => *target = source.clone(),
    }
}

/// Where `Draft::load` parks a file it could not parse.
pub fn corrupt_path() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    data_dir().join(format!("draft.json.corrupt-{stamp}"))
}

/// A draft sink: production writes the file, tests record the call.
type Sink = Box<dyn Fn(&Draft) -> io::Result<()> + Send + Sync>;

struct WriterInner {
    sink: Sink,
    /// The newest draft that is not on disk yet. Replaced, never appended to:
    /// a draft superseded before its write starts is never written.
    pending: Mutex<Option<Draft>>,
    /// Held for the whole write, so writes never overlap and a synchronous
    /// [`DraftWriter::flush`] waits for the one in flight instead of racing it.
    writing: Mutex<()>,
    /// A background pump owns `pending` until it finds it empty.
    running: AtomicBool,
}

impl WriterInner {
    fn pending(&self) -> MutexGuard<'_, Option<Draft>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn writing(&self) -> MutexGuard<'_, ()> {
        self.writing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Must be called with `writing` held.
    fn write(&self, draft: &Draft) {
        // A draft is crash insurance, not a user-visible operation: a failed
        // write leaves the previous file (atomic rename) and is not reported,
        // exactly as before.
        let _ = (self.sink)(draft);
    }
}

/// Serialises and writes `draft.json` off the UI thread.
///
/// The UI thread only hands over the text ([`Self::update`], one memcpy into
/// the pending draft) and asks for a write when the gate allows it
/// ([`Self::kick`]). The ~130 µs serialise and ~190 µs `write_atomic` of a
/// 200 KiB note run in [`Self::pump`] on the background executor.
///
/// Ordering, which is the whole point of the type:
///
/// * every change replaces `pending`, so only the newest text can be written;
/// * `writing` is held across the write, so at most one write is in flight;
/// * a pump that finds a change which arrived during its write loops and
///   writes it immediately after, so no keystroke is dropped;
/// * [`Self::flush`] takes the same lock, so it waits for the write in flight
///   and then writes whatever is newer: an older write can never land after
///   newer text.
#[derive(Clone)]
pub struct DraftWriter {
    inner: Arc<WriterInner>,
}

impl Default for DraftWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl DraftWriter {
    /// A writer for the draft path of this process.
    pub fn new() -> Self {
        let path = draft_path();
        Self::with_sink(Box::new(move |draft: &Draft| draft.save_to(&path)))
    }

    fn with_sink(sink: Sink) -> Self {
        Self {
            inner: Arc::new(WriterInner {
                sink,
                pending: Mutex::new(None),
                writing: Mutex::new(()),
                running: AtomicBool::new(false),
            }),
        }
    }

    /// Hand a whole draft over. Cheap: no clock, no disk, and the pending
    /// buffers are reused rather than reallocated.
    ///
    /// Called on every buffer change, so the pending draft is never older than
    /// the writer's next write.
    pub fn queue(&self, draft: Draft) {
        self.update(|pending| pending.copy_from(&draft));
    }

    /// Refresh the pending draft in place through `refresh`.
    ///
    /// The buffer's allocations are reused: a keystroke costs one memcpy, not
    /// an allocate-free pair of 200 KiB copies.
    pub fn update(&self, refresh: impl FnOnce(&mut Draft)) {
        let mut slot = self.inner.pending();
        match slot.as_mut() {
            Some(pending) => refresh(pending),
            None => {
                let mut pending = Draft::default();
                refresh(&mut pending);
                *slot = Some(pending);
            }
        }
    }

    /// Claim the background pump. `true` means the caller must run
    /// [`Self::pump`] on the background executor; `false` means one is already
    /// running and will pick up what was just queued.
    pub fn kick(&self) -> bool {
        !self.inner.running.swap(true, Ordering::SeqCst)
    }

    /// Write the newest waiting draft, then anything that arrived while that
    /// write ran, until nothing is left. Never blocks on the UI thread's work:
    /// `pending` is only held for a move, never across a write.
    pub fn pump(&self) {
        loop {
            // The write lock comes first: a pump that took a draft must be the
            // one holding it, or `flush` could slip between take and write.
            let writing = self.inner.writing();
            let mut pending = self.inner.pending();
            match pending.take() {
                Some(draft) => {
                    drop(pending);
                    self.inner.write(&draft);
                    drop(writing);
                }
                None => {
                    // Released under the lock: a `queue` either landed before
                    // this take (and is written next) or sees `running` false
                    // and starts a new pump.
                    self.inner.running.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }
    }

    /// Write what is waiting and wait for the write in flight.
    ///
    /// Returns once the newest queued draft is on disk: the last edit is never
    /// left behind by an older write that was already running.
    pub fn flush(&self) {
        let writing = self.inner.writing();
        let pending = self.inner.pending().take();
        if let Some(draft) = pending {
            self.inner.write(&draft);
        }
        drop(writing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &str) -> Draft {
        serde_json::from_str(raw).expect("draft parses")
    }

    #[test]
    fn compact_json_round_trips_and_omits_a_derivable_saved() {
        let draft = Draft {
            content: "# заметка\n\nтекст\n".repeat(64),
            saved: "# заметка\n\nтекст\n".repeat(64),
            name: "заметка.md".to_owned(),
            path: Some("/tmp/заметка.md".to_owned()),
            mode: ViewMode::Preview,
            theme: ThemeKind::Dark,
            vault: Some("/tmp".to_owned()),
            sidebar_open: false,
            ..Draft::default()
        };
        let json = draft.to_json().unwrap();

        assert!(!json.contains('\n'), "the layout is compact:\n{json}");
        assert!(!json.contains("\"saved\""), "saved is derived: {json}");
        assert!(
            json.len() < draft.content.len() * 2,
            "the buffer is stored once: {} B of text, {} B of draft",
            draft.content.len(),
            json.len()
        );

        let back = parsed(&json);
        assert_eq!(back.version, DRAFT_VERSION);
        assert_eq!(back.content, draft.content);
        // A file-backed draft comes back clean, exactly as `MdPad::new` reads
        // it: `saved` is `content`, not whatever the previous session typed.
        assert_eq!(back.saved, back.content);
        assert_eq!(back.name, draft.name);
        assert_eq!(back.path, draft.path);
        assert_eq!(back.mode, draft.mode);
        assert_eq!(back.theme, draft.theme);
        assert_eq!(back.vault, draft.vault);
        assert_eq!(back.sidebar_open, draft.sidebar_open);
    }

    #[test]
    fn untitled_draft_keeps_saved_only_when_it_differs() {
        let clean = Draft {
            content: "черновик".to_owned(),
            saved: "черновик".to_owned(),
            ..Draft::default()
        };
        let json = clean.to_json().unwrap();
        assert!(!json.contains("\"saved\""), "{json}");
        assert_eq!(parsed(&json), clean);

        let dirty = Draft {
            content: "черновик с правкой".to_owned(),
            saved: "черновик".to_owned(),
            ..Draft::default()
        };
        let json = dirty.to_json().unwrap();
        assert!(json.contains("\"saved\""), "{json}");
        assert_eq!(parsed(&json), dirty, "a dirty untitled buffer round-trips");
    }

    #[test]
    fn file_backed_draft_keeps_unsaved_edits() {
        // An edit that reached the draft but not the note: dropping `saved`
        // here makes the restart look clean, so autosave never writes the
        // restored text to the file.
        let dirty = Draft {
            content: "# план\nправка".to_owned(),
            saved: "# план".to_owned(),
            path: Some("/vault/plan.md".to_owned()),
            ..Draft::default()
        };
        let json = dirty.to_json().unwrap();
        assert!(json.contains("\"saved\""), "{json}");
        assert_eq!(
            parsed(&json),
            dirty,
            "a dirty file-backed buffer round-trips"
        );

        let clean = Draft {
            content: dirty.content.clone(),
            saved: dirty.content.clone(),
            path: Some("/vault/plan.md".to_owned()),
            ..Draft::default()
        };
        let json = clean.to_json().unwrap();
        assert!(
            !json.contains("\"saved\""),
            "still stored once when clean: {json}"
        );
    }

    #[test]
    fn older_drafts_without_saved_or_version_still_load() {
        // Version 0 (web/egui): no version field, document stored twice.
        let legacy = parsed(
            r#"{"content":"legacy","saved":"","name":"old.md","path":null,"mode":"split","theme":"light","sidebar_open":true}"#,
        );
        assert_eq!(legacy.version, 0, "`load` migrates this in memory");
        assert_eq!(legacy.content, "legacy");
        assert_eq!(legacy.saved, "", "an explicit empty saved is honoured");

        // Version 1 (pretty JSON, `saved` always present).
        let v1 = parsed(
            "{\n  \"version\": 1,\n  \"content\": \"a\",\n  \"saved\": \"b\",\n  \"name\": \"n.md\",\n  \"mode\": \"edit\"\n}",
        );
        assert_eq!(v1.version, 1);
        assert_eq!(v1.saved, "b");
        assert_eq!(v1.mode, ViewMode::Edit);
        assert!(v1.sidebar_open, "missing fields fall back to defaults");

        // A draft from the future keeps its version instead of being "migrated".
        let future = parsed(r#"{"version":9,"content":"x"}"#);
        assert_eq!(future.version, 9);
    }

    #[test]
    fn garbage_is_still_a_parse_error() {
        assert!(serde_json::from_str::<Draft>("{ not json").is_err());
        assert!(serde_json::from_str::<Draft>("").is_err());
    }

    // --- the write gate ------------------------------------------------

    #[test]
    fn first_change_is_written_immediately() {
        let now = Instant::now();
        assert!(draft_write_due(now, now, None));
    }

    #[test]
    fn keystrokes_inside_the_interval_are_held() {
        let start = Instant::now();
        let last = start + Duration::from_millis(1);
        let pending = start + Duration::from_millis(20);
        // 100 ms after the write: too soon, even though the change is 80 ms old.
        let now = start + Duration::from_millis(100);
        assert!(!draft_write_due(now, pending, Some(last)));
        assert!(draft_write_due(
            start + Duration::from_millis(260),
            pending,
            Some(last)
        ));
    }

    #[test]
    fn a_change_older_than_the_ceiling_is_forced_out() {
        let start = Instant::now();
        let pending = start;
        let now = start + DRAFT_WRITE_MAX_DELAY;
        // Just wrote: `spaced` is false, but the change must not wait more.
        assert!(draft_write_due(now, pending, Some(now)));
    }

    #[test]
    fn a_burst_of_keystrokes_costs_a_handful_of_writes() {
        let start = Instant::now();
        let step = Duration::from_millis(10);
        let mut last: Option<Instant> = None;
        let mut pending: Option<Instant> = None;
        let mut writes = 0;

        // One second of typing: 100 characters, 10 ms apart.
        for tick in 0..100u32 {
            let now = start + step * tick;
            pending.get_or_insert(now);
            let Some(since) = pending else { continue };
            if draft_write_due(now, since, last) {
                writes += 1;
                last = Some(now);
                pending = None;
            }
        }
        assert!(
            (1..=5).contains(&writes),
            "100 keystrokes must not be 100 writes: {writes}"
        );
    }

    // --- the background writer ------------------------------------------

    fn text(content: &str) -> Draft {
        Draft {
            content: content.to_owned(),
            saved: content.to_owned(),
            ..Draft::default()
        }
    }

    /// Records every write and the number of writes running at that moment,
    /// so overlapping writes are visible instead of merely unlikely.
    #[derive(Default)]
    struct Recorder {
        writes: Mutex<Vec<String>>,
        active: Mutex<usize>,
        max_active: Mutex<usize>,
    }

    impl Recorder {
        fn enter(&self, content: &str) -> usize {
            let mut active = self.active.lock().unwrap();
            *active += 1;
            let mut max = self.max_active.lock().unwrap();
            *max = (*max).max(*active);
            let mut writes = self.writes.lock().unwrap();
            writes.push(content.to_owned());
            writes.len()
        }

        fn leave(&self) {
            *self.active.lock().unwrap() -= 1;
        }
    }

    #[test]
    fn a_change_during_a_write_is_written_after_it_and_wins() {
        let recorder = Arc::new(Recorder::default());
        // The sink needs the writer it belongs to: a keystroke arrives while
        // the write is in flight, exactly as on a typing burst.
        let handle: Arc<std::sync::OnceLock<DraftWriter>> = Arc::new(std::sync::OnceLock::new());
        let writer = DraftWriter::with_sink({
            let recorder = recorder.clone();
            let handle = handle.clone();
            Box::new(move |draft: &Draft| {
                let nth = recorder.enter(&draft.content);
                if nth == 1 {
                    handle
                        .get()
                        .expect("writer installed")
                        .queue(text("second"));
                }
                recorder.leave();
                Ok(())
            })
        });
        assert!(handle.set(writer.clone()).is_ok(), "installed once");

        writer.queue(text("first"));
        assert!(writer.kick(), "the first draft starts the pump");
        writer.pump();

        assert_eq!(
            *recorder.writes.lock().unwrap(),
            ["first", "second"],
            "the draft queued during the write lands after it, not never"
        );
        assert_eq!(
            *recorder.max_active.lock().unwrap(),
            1,
            "one write at a time"
        );
    }

    #[test]
    fn a_flush_waits_for_the_write_in_flight_and_still_wins() {
        use std::sync::mpsc;
        use std::sync::Condvar;

        let recorder = Arc::new(Recorder::default());
        // The first write stops inside the sink until the test opens the gate,
        // so the flush below provably overlaps a write in flight.
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let writer = DraftWriter::with_sink({
            let recorder = recorder.clone();
            let gate = gate.clone();
            let entered = Mutex::new(Some(entered_tx));
            Box::new(move |draft: &Draft| {
                if let Some(tx) = entered.lock().unwrap().take() {
                    recorder.enter(&draft.content);
                    tx.send(()).expect("the test is listening");
                    let (open, ready) = &*gate;
                    let mut open = open.lock().unwrap();
                    while !*open {
                        open = ready.wait(open).unwrap();
                    }
                    recorder.leave();
                    return Ok(());
                }
                recorder.enter(&draft.content);
                recorder.leave();
                Ok(())
            })
        });

        writer.queue(text("old"));
        assert!(writer.kick(), "the background pump starts");
        let pump = {
            let writer = writer.clone();
            std::thread::spawn(move || writer.pump())
        };
        entered_rx.recv().expect("the pump is inside its write");

        // Queued while the write is blocked in the sink: this would hang if
        // `queue` needed the write lock.
        writer.queue(text("newest"));

        let flush = {
            let writer = writer.clone();
            std::thread::spawn(move || writer.flush())
        };
        // Let the flush block on the write lock, then let the pump finish.
        std::thread::sleep(Duration::from_millis(20));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();

        pump.join().expect("pump finished");
        flush.join().expect("flush finished");

        assert_eq!(
            *recorder.writes.lock().unwrap(),
            ["old", "newest"],
            "the newest text is written last and nothing is written twice"
        );
        assert_eq!(
            *recorder.max_active.lock().unwrap(),
            1,
            "the flush waits instead of writing alongside the pump"
        );
    }

    #[test]
    fn a_superseded_draft_is_never_written() {
        let recorder = Arc::new(Recorder::default());
        let writer = DraftWriter::with_sink({
            let recorder = recorder.clone();
            Box::new(move |draft: &Draft| {
                recorder.enter(&draft.content);
                recorder.leave();
                Ok(())
            })
        });

        // Three keystrokes before the gate opens: one write, with the last one.
        writer.queue(text("a"));
        writer.queue(text("ab"));
        writer.queue(text("abc"));
        assert!(writer.kick());
        writer.pump();

        assert_eq!(*recorder.writes.lock().unwrap(), ["abc"]);
    }
}
