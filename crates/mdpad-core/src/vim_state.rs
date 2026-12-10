//! Window-free Vim session state.
//!
//! `MdPad` owns everything that needs the editor (`TextareaState`), a window
//! or the clipboard. This module owns the plain data the key handlers carry
//! between keystrokes: the mode, the visual selection, the half-typed command
//! (pending operator, text object, count, one-key prefixes), named marks, the
//! `:`/`/` command line, the registers, the search pattern, the dot repeat and
//! the undo history.
//!
//! The fields stay private so a mode change or a consumed count cannot drift
//! between call sites; every transition goes through a named method and is
//! covered by the tests at the bottom of this file.

use crate::vim::{Register, Registers};

/// Vim editing mode.
///
/// Defined here with the rest of the session state; `crate::app` re-exports
/// it so `mdpad_core::app::VimMode` keeps working for the UI modules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VimMode {
    Normal,
    Insert,
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
    Command,
}

/// Visual-mode selection and the block-insert bookkeeping.
///
/// Arrow keys and mouse drags are owned by the text input, so `MdPad`
/// re-derives the pair from the editor selection and pushes it back through
/// [`VimState::set_visual_selection`]; every other move names the end it
/// changes (`set_head`, `set_line_target`, `set_block_head`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisualState {
    /// Where the selection started; `None` outside visual mode.
    anchor: Option<usize>,
    /// Moving end of the charwise selection.
    head: usize,
    /// Moving end of linewise visual mode, kept as a byte offset.
    line_target: usize,
    /// Last pair and mode, put back by `gv`.
    last: Option<(usize, usize, VimMode)>,
    /// Top-left / bottom-right corners of a block selection, as row, column.
    block_anchor: Option<(usize, usize)>,
    block_head: Option<(usize, usize)>,
    /// Insert offsets of a block `I`/`A`/`c`, one per row.
    block_offsets: Option<Vec<usize>>,
    /// Text typed so far in that block insert, for the dot repeat.
    block_typed: String,
}

impl VisualState {
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    pub fn head(&self) -> usize {
        self.head
    }

    pub fn line_target(&self) -> usize {
        self.line_target
    }

    pub fn last(&self) -> Option<(usize, usize, VimMode)> {
        self.last
    }

    pub fn block_anchor(&self) -> Option<(usize, usize)> {
        self.block_anchor
    }

    pub fn block_head(&self) -> Option<(usize, usize)> {
        self.block_head
    }

    pub fn block_typed(&self) -> &str {
        &self.block_typed
    }

    /// Rows and columns of the block, ordered low to high.
    ///
    /// Vim allows the head above or left of the anchor, so the rectangle is
    /// always derived from the two corners instead of assuming an order.
    pub fn block_bounds(&self) -> Option<(usize, usize, usize, usize)> {
        let anchor = self.block_anchor?;
        let head = self.block_head?;
        Some((
            anchor.0.min(head.0),
            anchor.0.max(head.0),
            anchor.1.min(head.1),
            anchor.1.max(head.1),
        ))
    }

    /// Start a charwise selection on `cursor`: it is both ends.
    pub fn start(&mut self, cursor: usize) {
        self.anchor = Some(cursor);
        self.head = cursor;
    }

    /// Start a linewise selection at `anchor`, moving towards `target`.
    pub fn start_line(&mut self, anchor: usize, target: usize) {
        self.anchor = Some(anchor);
        self.line_target = target;
    }

    /// Start a block selection on `point`, collapsed to one cell.
    pub fn start_block(&mut self, point: (usize, usize)) {
        self.block_anchor = Some(point);
        self.block_head = Some(point);
    }

    pub fn set_anchor(&mut self, anchor: Option<usize>) {
        self.anchor = anchor;
    }

    pub fn set_head(&mut self, head: usize) {
        self.head = head;
    }

    /// Push a pair derived from the editor selection back into the session.
    pub fn set_pair(&mut self, anchor: usize, head: usize) {
        self.anchor = Some(anchor);
        self.head = head;
    }

    pub fn set_line_target(&mut self, target: usize) {
        self.line_target = target;
    }

    pub fn set_block_pair(&mut self, anchor: (usize, usize), head: (usize, usize)) {
        self.block_anchor = Some(anchor);
        self.block_head = Some(head);
    }

    pub fn set_block_head(&mut self, head: (usize, usize)) {
        self.block_head = Some(head);
    }

    /// `o` in block mode: the two corners trade places.
    pub fn swap_block_ends(&mut self) {
        std::mem::swap(&mut self.block_anchor, &mut self.block_head);
    }

    /// Leave visual mode: remember the pair for `gv` and drop the anchor.
    /// The head is left alone, as Vim keeps it for the next `v`.
    pub fn leave(&mut self, mode: VimMode) {
        if let Some(anchor) = self.anchor.take() {
            self.last = Some((anchor, self.head, mode));
        }
    }

    /// Leave block mode, remembering the byte pair its corners map to.
    pub fn leave_block(&mut self, last: Option<(usize, usize)>) {
        if let Some((anchor, head)) = last {
            self.last = Some((anchor, head, VimMode::VisualBlock));
        }
        self.block_anchor = None;
        self.block_head = None;
    }

    /// Put a remembered selection back, ready for `MdPad` to paint it.
    pub fn restore(&mut self, anchor: usize, head: usize) {
        self.anchor = Some(anchor);
        self.head = head;
        self.line_target = head;
    }

    pub fn begin_block_insert(&mut self, offsets: Vec<usize>) {
        self.block_offsets = Some(offsets);
        self.block_typed.clear();
        self.block_anchor = None;
        self.block_head = None;
    }

    pub fn block_insert(&self) -> Option<&[usize]> {
        self.block_offsets.as_deref()
    }

    /// Block insert typed `input` at every offset, which all moved by its
    /// length.
    pub fn record_block_input(&mut self, offsets: Vec<usize>, input: &str) {
        self.block_offsets = Some(offsets);
        self.block_typed.push_str(input);
    }

    /// Block insert deleted one character: the offsets already moved back.
    pub fn record_block_backspace(&mut self, offsets: Vec<usize>) {
        self.block_offsets = Some(offsets);
        self.block_typed.pop();
    }

    /// End the block insert: the typed text for the dot repeat and the row
    /// offsets the caller needs to place the cursor.
    pub fn finish_block_insert(&mut self) -> (String, Vec<usize>) {
        let typed = std::mem::take(&mut self.block_typed);
        let offsets = self.block_offsets.take().unwrap_or_default();
        (typed, offsets)
    }
}

/// A change `.` can replay.
///
/// Plain data on purpose: every variant names the keys and the text needed to
/// re-run the change, so the repeat state stays independent of the editor and
/// the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimRepeat {
    Operator {
        operator: char,
        motion: String,
        count: usize,
    },
    DeleteLines {
        operator: char,
        count: usize,
    },
    Replace {
        ch: char,
        count: usize,
    },
    Toggle {
        count: usize,
    },
    Join {
        count: usize,
    },
    Paste {
        register: Option<char>,
        before: bool,
        count: usize,
    },
    Insert {
        kind: char,
        text: String,
    },
    Change {
        motion: String,
        count: usize,
        text: String,
    },
    ChangeLines {
        count: usize,
        text: String,
    },
    Indent {
        right: bool,
        count: usize,
    },
}

/// The change a `c`/`s`/`C`/`cc` opened.
///
/// Kept from the moment the operator deletes until `Esc` ends the insert; the
/// typed text then turns it into a [`VimRepeat::Change`] or
/// [`VimRepeat::ChangeLines`]. The operator is always a change, so only the
/// motion, its count and its shape are stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeContext {
    motion: String,
    count: usize,
    lines: bool,
}

impl ChangeContext {
    /// Motion key(s) that were deleted, e.g. `w` or `i(`.
    pub fn motion(&self) -> &str {
        &self.motion
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// The motion was linewise (`cc`, `S`, `c$` on a whole line).
    pub fn lines(&self) -> bool {
        self.lines
    }
}

/// Dot-repeat state: the last change, the insert context a finished insert
/// diffs itself against, and the flag that keeps a replay from recording
/// itself as a new change.
#[derive(Clone, Debug)]
pub struct RepeatState {
    /// Change `.` replays; `None` until the first change.
    last: Option<VimRepeat>,
    /// Document as it was when the insert started, for `inserted_text`.
    insert_base: String,
    /// Key that opened the insert (`i`, `a`, `o`, `O`, `R`, ...).
    insert_kind: char,
    /// A `c` waiting for its insert to end, see [`ChangeContext`].
    change: Option<ChangeContext>,
    /// `.` is running: no change may be recorded from the keys it types.
    replaying: bool,
}

impl Default for RepeatState {
    fn default() -> Self {
        Self {
            last: None,
            insert_base: String::new(),
            insert_kind: 'i',
            change: None,
            replaying: false,
        }
    }
}

impl RepeatState {
    /// The change `.` would replay.
    pub fn last(&self) -> Option<&VimRepeat> {
        self.last.as_ref()
    }

    /// Remember `repeat` as the change `.` replays.
    ///
    /// A freshly recorded change also ends a replay: every recording call site
    /// is guarded by [`Self::replaying`], so a replay never records and cannot
    /// be cut short by this.
    pub fn record(&mut self, repeat: VimRepeat) {
        self.last = Some(repeat);
        self.replaying = false;
    }

    /// Document as it was when the insert started.
    pub fn insert_base(&self) -> &str {
        &self.insert_base
    }

    /// Key that opened the insert, replayed by `.`.
    pub fn insert_kind(&self) -> char {
        self.insert_kind
    }

    /// An insert is starting: fix the text typed afterwards to diff against and
    /// the key that opened it.
    pub fn begin_insert(&mut self, kind: char, base: String) {
        self.insert_base = base;
        self.insert_kind = kind;
    }

    /// Forget the insert context. The base is emptied, not kept as a stale
    /// offset into a document that may have changed since.
    pub fn clear_insert(&mut self) {
        self.insert_base.clear();
        self.insert_kind = 'i';
    }

    /// `c` deleted its motion and is about to insert: remember what `Esc` has
    /// to turn into a repeatable change.
    pub fn begin_change(&mut self, motion: &str, count: usize, lines: bool) {
        self.change = Some(ChangeContext {
            motion: motion.to_owned(),
            count,
            lines,
        });
    }

    /// The `c` whose insert is still open, if any.
    pub fn change(&self) -> Option<&ChangeContext> {
        self.change.as_ref()
    }

    /// Take the open `c`: `Esc` consumes it exactly once.
    pub fn take_change(&mut self) -> Option<ChangeContext> {
        self.change.take()
    }

    /// Drop the open `c` without recording it.
    pub fn clear_change(&mut self) {
        self.change = None;
    }

    /// `.` is running, so the keys it feeds must not record a new repeat.
    pub fn replaying(&self) -> bool {
        self.replaying
    }

    /// Copy the change to replay and mark the replay in progress; `None` when
    /// there is nothing to repeat, and then the flag stays down.
    pub fn begin_replay(&mut self) -> Option<VimRepeat> {
        let repeat = self.last.clone()?;
        self.replaying = true;
        Some(repeat)
    }

    pub fn finish_replay(&mut self) {
        self.replaying = false;
    }
}

/// One undo step as the callers see it: the buffer and the cursor byte offset
/// it was left at.
///
/// Plain data on purpose: `MdPad` takes a snapshot from its `content` and the
/// editor selection and puts one back through `vim_restore`, so the history
/// never has to know about the editor, the window or GPUI. The whole buffer is
/// only what crosses this boundary — [`UndoState`] stores older steps as
/// deltas, see [`StoredText`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimSnapshot {
    text: String,
    cursor: usize,
}

impl VimSnapshot {
    pub fn new(text: String, cursor: usize) -> Self {
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The buffer and the cursor to put back, by value: restoring moves the
    /// text instead of copying it.
    pub fn into_parts(self) -> (String, usize) {
        (self.text, self.cursor)
    }
}

/// Length of the leading bytes `a` and `b` share.
///
/// A byte-at-a-time loop over a 200 KB note costs ~70 µs — more than the clone
/// that feeds a push — so the scan walks in doubling blocks compared as slices
/// (one wide `memcmp` each) and halves the first differing block down to a
/// single byte. The cost is one pass over the shared bytes, like a `memcmp`.
fn shared_prefix(a: &[u8], b: &[u8]) -> usize {
    let limit = a.len().min(b.len());
    let mut shared = 0;
    let mut block = 8;
    while shared < limit {
        let end = (shared + block).min(limit);
        if a[shared..end] != b[shared..end] {
            // `shared` bytes match, `end` do not: halve until one is left.
            let (mut low, mut high) = (shared, end);
            while high - low > 1 {
                let mid = low + (high - low) / 2;
                if a[low..mid] == b[low..mid] {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            return low;
        }
        shared = end;
        block = (block * 2).min(4096);
    }
    limit
}

/// Length of the trailing bytes `a` and `b` share, at most `cap`.
///
/// `cap` keeps the tail scan out of the bytes the prefix already covers, so
/// the two cuts can never overlap.
fn shared_suffix(a: &[u8], b: &[u8], cap: usize) -> usize {
    let limit = cap.min(a.len()).min(b.len());
    let mut shared = 0;
    let mut block = 8;
    while shared < limit {
        let end = (shared + block).min(limit);
        let (a_end, b_end) = (a.len() - shared, b.len() - shared);
        if a[a.len() - end..a_end] != b[b.len() - end..b_end] {
            let (mut low, mut high) = (shared, end);
            while high - low > 1 {
                let mid = low + (high - low) / 2;
                // The `mid - shared` bytes just before the known-equal tail.
                if a[a.len() - mid..a_end] == b[b.len() - mid..b_end] {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            return low;
        }
        shared = end;
        block = (block * 2).min(4096);
    }
    limit
}

/// Text of one undo step, stored one of two ways.
///
/// A stack of whole buffers costs `depth × document`: 100 steps of the 200 KB
/// bench note are 19 MiB, while consecutive states differ by a single edit. So
/// only the newest step of a stack keeps the whole buffer; every older step
/// keeps just the bytes the two copies do not share — the unchanged `prefix`
/// and `suffix` around the edited middle. Undo pays one `O(document)` copy per
/// press to rebuild a buffer, which is the copy the editor needs anyway.
///
/// Both cuts always fall on character boundaries, so `inserted` is valid UTF-8
/// and a rebuild can never slice through a character.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StoredText {
    /// The whole buffer; only ever the newest step of a stack.
    Full(String),
    /// `newer[..prefix] + inserted + newer[newer.len() - suffix..]`.
    Delta {
        prefix: usize,
        suffix: usize,
        inserted: String,
    },
}

impl StoredText {
    /// `older` as a delta against `newer`, whose shared leading length `prefix`
    /// the caller has already measured (that measurement is also how a push
    /// tells an identical buffer apart without comparing the bytes twice).
    fn delta(newer: &str, older: &str, prefix: usize) -> Self {
        let limit = newer.len().min(older.len());
        debug_assert!(prefix <= limit, "prefix must fit both copies");
        let mut prefix = prefix;
        let mut suffix = shared_suffix(newer.as_bytes(), older.as_bytes(), limit - prefix);
        // The first differing byte may sit inside a two-byte character whose
        // lead byte matched, and the same goes for a shared tail ("А" and "ѐ"
        // share their second byte). Back both cuts up to whole characters:
        // shrinking them only frees bytes, so they never meet.
        while !newer.is_char_boundary(prefix) {
            prefix -= 1;
        }
        while suffix > 0 && !newer.is_char_boundary(newer.len() - suffix) {
            suffix -= 1;
        }
        Self::Delta {
            prefix,
            suffix,
            inserted: older[prefix..older.len() - suffix].to_owned(),
        }
    }

    /// Bytes of text this step keeps: what the byte budget counts.
    fn bytes(&self) -> usize {
        match self {
            Self::Full(text) => text.len(),
            Self::Delta { inserted, .. } => inserted.len(),
        }
    }

    /// The whole buffer this delta was cut from `newer`.
    fn rebuild(&self, newer: &str) -> String {
        let Self::Delta {
            prefix,
            suffix,
            inserted,
        } = self
        else {
            unreachable!("only a delta is rebuilt");
        };
        let mut text = String::with_capacity(prefix + inserted.len() + suffix);
        text.push_str(&newer[..*prefix]);
        text.push_str(inserted);
        text.push_str(&newer[newer.len() - *suffix..]);
        text
    }
}

/// One step of the history: the cursor it was left at and its stored text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoEntry {
    cursor: usize,
    text: StoredText,
}

impl UndoEntry {
    fn bytes(&self) -> usize {
        self.text.bytes()
    }

    /// Trade the delta this step holds for the buffer it was cut from `newer`.
    fn expand(&mut self, newer: &str) {
        let text = self.text.rebuild(newer);
        self.text = StoredText::Full(text);
    }
}

/// One direction of the history, oldest first.
///
/// The newest entry holds the whole buffer and every older entry is a delta
/// against the entry above it, so dropping the oldest means dropping a delta,
/// and no entry ever points at a copy that has already been evicted.
#[derive(Clone, Debug, Default)]
struct SnapshotStack {
    entries: Vec<UndoEntry>,
    /// Sum of the entries' stored text, see [`StoredText::bytes`].
    bytes: usize,
}

impl SnapshotStack {
    /// Record `snapshot` as the newest step, trading the buffer the previous
    /// newest step kept for a delta against the new one.
    ///
    /// An unchanged document is not pushed at all: one insert would otherwise
    /// fill the stack with copies of the same text, and Vim coalesces that
    /// typing into a single undo step. The shared-prefix measurement that
    /// decides this is the one the delta needs anyway.
    fn push(&mut self, snapshot: VimSnapshot) {
        let VimSnapshot { text, cursor } = snapshot;
        if let Some(top) = self.entries.last_mut() {
            let StoredText::Full(base) = &top.text else {
                unreachable!("the newest step holds the buffer");
            };
            let shared = shared_prefix(base.as_bytes(), text.as_bytes());
            if shared == base.len() && base.len() == text.len() {
                return;
            }
            let delta = StoredText::delta(&text, base, shared);
            self.bytes -= top.bytes();
            top.text = delta;
            self.bytes += top.bytes();
        }
        self.bytes += text.len();
        self.entries.push(UndoEntry {
            cursor,
            text: StoredText::Full(text),
        });
    }

    /// Pop the newest step and turn the delta beneath it back into a buffer.
    ///
    /// The popped step was the only copy the delta could be cut against, so it
    /// has to be rebuilt now, before the caller can drop it.
    fn pop(&mut self) -> Option<VimSnapshot> {
        let newest = self.entries.pop()?;
        let StoredText::Full(text) = newest.text else {
            unreachable!("the newest step holds the buffer");
        };
        self.bytes -= text.len();
        if let Some(next) = self.entries.last_mut() {
            self.bytes -= next.bytes();
            next.expand(&text);
            self.bytes += next.bytes();
        }
        Some(VimSnapshot::new(text, newest.cursor))
    }

    /// Drop the oldest steps until both limits hold.
    ///
    /// The newest step always stays, even over budget: it is the base every
    /// older delta is cut against, and a `u` with nothing to return to is
    /// worse than a one-step history on a note bigger than the budget.
    fn trim(&mut self, limit: usize, budget: usize) {
        while self.entries.len() > limit || (self.bytes > budget && self.entries.len() > 1) {
            let oldest = self.entries.remove(0);
            self.bytes -= oldest.bytes();
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

/// Vim's `u`/`Ctrl-R` history.
///
/// One stack per direction, as in Vim: a new change goes on the undo stack and
/// drops the redo branch, a `u` moves the current state onto the redo stack and
/// a `Ctrl-R` moves it back. Both the step count and the byte budget apply to
/// the undo stack only; the redo branch cannot outgrow it (it gains one step
/// per `u`, and its deltas are the same adjacent pairs the undo stack held), so
/// it stays within one buffer plus that budget.
#[derive(Clone, Debug, Default)]
pub struct UndoState {
    undo: SnapshotStack,
    redo: SnapshotStack,
}

impl UndoState {
    /// Undo depth `u` can reach before the oldest change is forgotten.
    pub const LIMIT: usize = 100;

    /// Byte budget for the text the undo stack keeps: 8 MiB.
    ///
    /// The step count bounds nothing by itself — 100 whole buffers of the
    /// 200 KB bench note are 19 MiB. Deltas put a normal history far below this
    /// (0.2 MiB on that note), so the budget never bites there and all 100
    /// steps stay. It only bites when edits rewrite large parts of a large
    /// note, and then it trades the oldest steps for memory instead of growing
    /// without bound: 8 MiB is 40 whole copies of a 200 KB note and 0.2 % of a
    /// 4 GB machine — a ceiling a text editor can always afford.
    pub const BYTES: usize = 8 * 1024 * 1024;

    /// Record `snapshot` as the state a `u` returns to.
    ///
    /// An unchanged document is not pushed twice: one insert would otherwise
    /// fill the stack with copies of the same text, and Vim coalesces that
    /// typing into a single undo step. The redo branch is dropped either way,
    /// because a new change ends the branch regardless.
    pub fn push_undo(&mut self, snapshot: VimSnapshot) {
        self.undo.push(snapshot);
        self.undo.trim(Self::LIMIT, Self::BYTES);
        self.redo.clear();
    }

    /// Pop the state `u` restores and keep `current` for `Ctrl-R`.
    pub fn take_undo(&mut self, current: VimSnapshot) -> Option<VimSnapshot> {
        let previous = self.undo.pop()?;
        self.redo.push(current);
        Some(previous)
    }

    /// Pop the state `Ctrl-R` restores and keep `current` for `u`.
    pub fn take_redo(&mut self, current: VimSnapshot) -> Option<VimSnapshot> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        Some(next)
    }

    /// Drop both stacks: another document has nothing to undo.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.entries.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.entries.is_empty()
    }

    /// Changes a `u` can still walk back.
    pub fn depth(&self) -> usize {
        self.undo.len()
    }

    /// States `Ctrl-R` can still walk forward.
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Bytes of text the undo stack holds: the newest buffer whole, every older
    /// step only its edited middle. Excludes `Vec` headers and allocator slack.
    pub fn bytes(&self) -> usize {
        self.undo.bytes
    }
}

/// The `:`/`/`/`?` command line: the opening key, the text typed after it and
/// the document `MdPad` puts back when the line closes.
///
/// Plain data on purpose: command mode keeps the editor readonly but focused,
/// so the keys still reach the text input. `MdPad` snapshots the document when
/// the line opens and restores it when the newline arrives; the buffer itself
/// never touches the editor.
#[derive(Clone, Debug)]
pub struct CommandLine {
    /// Text typed after the opening key.
    buffer: String,
    /// Opening key: `:`, `/` or `?`.
    kind: char,
    /// Document as it was when the line opened.
    snapshot: String,
    /// Cursor that document is restored with.
    cursor: usize,
    /// A `:` command typed in the editor, waiting for the newline cleanup.
    pending: Option<String>,
    /// The input is about to append a newline; the snapshot goes back first.
    cleanup: bool,
}

impl Default for CommandLine {
    fn default() -> Self {
        Self {
            buffer: String::new(),
            kind: ':',
            snapshot: String::new(),
            cursor: 0,
            pending: None,
            cleanup: false,
        }
    }
}

impl CommandLine {
    /// Opening key of the line, which also decides what it means on `Enter`.
    pub fn kind(&self) -> char {
        self.kind
    }

    /// A `/` or `?` line is a search, a `:` line is an ex command.
    pub fn is_search(&self) -> bool {
        matches!(self.kind, '/' | '?')
    }

    /// What the status bar paints: the opening key and the typed text.
    pub fn prompt(&self) -> String {
        format!("{}{}", self.kind, self.buffer)
    }

    /// The typed text without the opening `:`, `/` or `?` prefix.
    pub fn text(&self) -> &str {
        &self.buffer
    }

    /// Document as it was when the line opened.
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }

    /// Cursor `snapshot` is restored with.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Open a line on `kind`, forgetting the text of the previous one.
    pub fn begin(&mut self, kind: char, snapshot: String, cursor: usize) {
        self.buffer.clear();
        self.kind = kind;
        self.snapshot = snapshot;
        self.cursor = cursor;
    }

    /// Drop the typed text, e.g. after running it or leaving command mode. The
    /// kind and the snapshot stay: the snapshot is read once the newline has
    /// been cleaned up, which happens after `Enter` already cleared the text.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    pub fn push(&mut self, ch: char) {
        self.buffer.push(ch);
    }

    /// `Backspace`: the last typed character, if any.
    pub fn pop(&mut self) -> Option<char> {
        self.buffer.pop()
    }

    /// Trimmed command to run, clearing the text so the same command is never
    /// run twice.
    pub fn take_trimmed(&mut self) -> String {
        let command = self.buffer.trim().to_owned();
        self.buffer.clear();
        command
    }

    /// A command waiting for its newline to be cleaned up.
    pub fn set_pending(&mut self, command: Option<String>) {
        self.pending = command;
    }

    /// The command `Enter` queued, consumed once.
    pub fn take_pending(&mut self) -> Option<String> {
        self.pending.take()
    }

    /// `Enter` was pressed: the editor is about to gain a newline that has to
    /// be undone before the command runs.
    pub fn begin_cleanup(&mut self) {
        self.cleanup = true;
    }

    /// Whether a newline cleanup is due; it is then cleared.
    pub fn take_cleanup(&mut self) -> bool {
        std::mem::take(&mut self.cleanup)
    }
}

/// One-key prefixes waiting for the second key of a Vim command.
///
/// Every prefix here is consumed by exactly the next key, so each pair is a
/// `set` plus a `take`: `d`/`y`/`c` wait for their motion, `v`/`V` force that
/// motion linewise or exclusive, `g` waits for the motion letter and
/// `f`/`F`/`t`/`T` wait for the character to find. The last completed find is
/// kept for `;` and `,`.
#[derive(Clone, Debug, Default)]
pub struct Prefixes {
    /// `v`/`V` typed after an operator: force the next motion's shape.
    force: Option<char>,
    /// `g` typed after an operator, waiting for `g`/`e`/`E`.
    operator_g: bool,
    /// `f`/`F`/`t`/`T` typed after an operator, waiting for the character.
    find: Option<char>,
    /// Last `f`/`t` and its character, replayed by `;` and `,`.
    last_find: Option<(char, char)>,
}

impl Prefixes {
    pub fn force(&self) -> Option<char> {
        self.force
    }

    pub fn set_force(&mut self, force: Option<char>) {
        self.force = force;
    }

    /// Consume the force: the motion that follows is one command.
    pub fn take_force(&mut self) -> Option<char> {
        self.force.take()
    }

    pub fn clear_force(&mut self) {
        self.force = None;
    }

    pub fn operator_g(&self) -> bool {
        self.operator_g
    }

    pub fn set_operator_g(&mut self, on: bool) {
        self.operator_g = on;
    }

    /// Consume the `g`: one motion follows.
    pub fn take_operator_g(&mut self) -> bool {
        std::mem::take(&mut self.operator_g)
    }

    pub fn find(&self) -> Option<char> {
        self.find
    }

    pub fn set_find(&mut self, key: Option<char>) {
        self.find = key;
    }

    /// Consume the find prefix: the next key is the character to find.
    pub fn take_find(&mut self) -> Option<char> {
        self.find.take()
    }

    pub fn clear_find(&mut self) {
        self.find = None;
    }

    /// Last `f`/`t` command and its character.
    pub fn last_find(&self) -> Option<(char, char)> {
        self.last_find
    }

    /// Remember a completed find, which `;` and `,` replay.
    pub fn remember_find(&mut self, command: char, ch: char) {
        self.last_find = Some((command, ch));
    }
}

/// Named marks (`m{a-z}`) as byte offsets into the document.
///
/// The offsets are kept here rather than on the editor: `'` and `` ` `` jump
/// to them by moving the cursor, so the store never needs a window.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    offsets: std::collections::HashMap<char, usize>,
}

impl Marks {
    /// Offset mark `name` points at.
    pub fn get(&self, name: char) -> Option<usize> {
        self.offsets.get(&name).copied()
    }

    /// Point mark `name` at `offset`, replacing an earlier position.
    pub fn set(&mut self, name: char, offset: usize) {
        self.offsets.insert(name, offset);
    }

    /// Drop one mark, or every mark when no name is given.
    pub fn clear(&mut self, name: Option<char>) {
        match name {
            Some(name) => {
                self.offsets.remove(&name);
            }
            None => self.offsets.clear(),
        }
    }
}

/// Session state that survives between keystrokes but needs no window.
#[derive(Clone, Debug)]
pub struct VimState {
    mode: VimMode,
    /// Anchor, head, line target and block-insert state, see [`VisualState`].
    visual: VisualState,
    /// Last change, insert context and replay flag, see [`RepeatState`].
    repeat: RepeatState,
    /// `u`/`Ctrl-R` history, see [`UndoState`].
    undo: UndoState,
    /// Column `j`/`k` try to keep when the line is too short.
    curswant: Option<usize>,
    /// Operator or prefix waiting for one more key (`d`, `g`, `f`, ...).
    pending: Option<char>,
    /// `i`/`a` waiting for the object key after an operator.
    text_object: Option<char>,
    /// Digits typed before a command, kept as text because `0` starts nothing.
    count: String,
    /// Count already read before an operator, multiplied with the motion count.
    operator_count: usize,
    registers: Registers,
    /// Last yanked/deleted text, as Vim does with the unnamed register.
    yank: String,
    /// Register named by `"x`, consumed by the next delete or yank.
    register: Option<char>,
    /// `"` was typed and the register name is still to come.
    register_prefix: bool,
    search: Option<String>,
    search_forward: bool,
    ignore_case: bool,
    /// The ex/search command line, see [`CommandLine`].
    command: CommandLine,
    /// One-key prefixes and the last find, see [`Prefixes`].
    prefixes: Prefixes,
    /// Named marks, see [`Marks`].
    marks: Marks,
    /// The last letter typed was Cyrillic, so the next punctuation key comes
    /// from a Russian layout and maps back to its US position (`/` stays `/`).
    ru_layout: bool,
}

impl Default for VimState {
    fn default() -> Self {
        Self {
            mode: VimMode::Normal,
            visual: VisualState::default(),
            repeat: RepeatState::default(),
            undo: UndoState::default(),
            curswant: None,
            pending: None,
            text_object: None,
            count: String::new(),
            operator_count: 1,
            registers: Registers::default(),
            yank: String::new(),
            register: None,
            register_prefix: false,
            search: None,
            search_forward: true,
            ignore_case: false,
            command: CommandLine::default(),
            prefixes: Prefixes::default(),
            marks: Marks::default(),
            ru_layout: false,
        }
    }
}

impl VimState {
    /// Fresh state: Normal when Vim is on, Insert when it is off.
    pub fn new(vim: bool) -> Self {
        Self {
            mode: if vim {
                VimMode::Normal
            } else {
                VimMode::Insert
            },
            ..Self::default()
        }
    }

    // --- mode -------------------------------------------------------

    pub fn mode(&self) -> VimMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: VimMode) {
        self.mode = mode;
    }

    // --- visual selection -------------------------------------------

    /// The visual selection, for reading the pair and the block corners.
    pub fn visual(&self) -> &VisualState {
        &self.visual
    }

    /// `v` from Normal (or `v` in linewise mode): both ends on the cursor.
    pub fn enter_visual(&mut self, cursor: usize) {
        self.visual.start(cursor);
        self.mode = VimMode::Visual;
    }

    /// `V`: the line of `anchor` starts the selection, `target` moves it.
    pub fn enter_visual_line(&mut self, anchor: usize, target: usize) {
        self.visual.start_line(anchor, target);
        self.mode = VimMode::VisualLine;
    }

    /// `Ctrl-V`: a one-cell block on `point`.
    pub fn enter_visual_block(&mut self, point: (usize, usize)) {
        self.visual.start_block(point);
        self.mode = VimMode::VisualBlock;
    }

    /// Adopt the pair the editor selection ended up with, after the input
    /// handled an arrow key or a mouse drag on its own.
    pub fn set_visual_selection(&mut self, anchor: usize, head: usize) {
        self.visual.set_pair(anchor, head);
    }

    /// Move the head; the anchor stays where the selection began.
    pub fn set_visual_head(&mut self, head: usize) {
        self.visual.set_head(head);
    }

    pub fn set_visual_line_target(&mut self, target: usize) {
        self.visual.set_line_target(target);
    }

    pub fn set_visual_block(&mut self, anchor: (usize, usize), head: (usize, usize)) {
        self.visual.set_block_pair(anchor, head);
    }

    pub fn set_visual_block_head(&mut self, head: (usize, usize)) {
        self.visual.set_block_head(head);
    }

    pub fn swap_visual_block_ends(&mut self) {
        self.visual.swap_block_ends();
    }

    pub fn begin_visual_block_insert(&mut self, offsets: Vec<usize>) {
        self.visual.begin_block_insert(offsets);
    }

    pub fn visual_block_insert(&self) -> Option<&[usize]> {
        self.visual.block_insert()
    }

    pub fn record_visual_block_input(&mut self, offsets: Vec<usize>, input: &str) {
        self.visual.record_block_input(offsets, input);
    }

    pub fn record_visual_block_backspace(&mut self, offsets: Vec<usize>) {
        self.visual.record_block_backspace(offsets);
    }

    pub fn finish_visual_block_insert(&mut self) -> (String, Vec<usize>) {
        self.visual.finish_block_insert()
    }

    /// Leave visual mode for Normal, remembering the pair for `gv`.
    pub fn leave_visual(&mut self, mode: VimMode) {
        self.visual.leave(mode);
        self.mode = VimMode::Normal;
    }

    /// Leave block mode for Normal, remembering the byte pair `last` when the
    /// rectangle still maps to one.
    pub fn leave_visual_block(&mut self, last: Option<(usize, usize)>) {
        self.visual.leave_block(last);
        self.mode = VimMode::Normal;
    }

    /// `gv`: put a remembered selection (and its mode) back.
    pub fn restore_visual(&mut self, anchor: usize, head: usize, mode: VimMode) {
        self.visual.restore(anchor, head);
        self.mode = mode;
    }

    /// Drop the anchor without recording a `gv` pair. Used when Vim itself is
    /// toggled off: the rest of the visual state is unreachable in Normal.
    pub fn clear_visual_anchor(&mut self) {
        self.visual.set_anchor(None);
    }

    // --- dot repeat -------------------------------------------------

    /// Remember `repeat` as the change `.` replays.
    pub fn record_repeat(&mut self, repeat: VimRepeat) {
        self.repeat.record(repeat);
    }

    /// The change `.` would replay.
    pub fn last_repeat(&self) -> Option<&VimRepeat> {
        self.repeat.last()
    }

    /// Copy the change `.` replays and mark the replay in progress.
    pub fn begin_replay(&mut self) -> Option<VimRepeat> {
        self.repeat.begin_replay()
    }

    pub fn finish_replay(&mut self) {
        self.repeat.finish_replay();
    }

    /// `.` is running: the keys it feeds must not record a new repeat.
    pub fn replaying(&self) -> bool {
        self.repeat.replaying()
    }

    /// Document as it was when the insert started.
    pub fn insert_base(&self) -> &str {
        self.repeat.insert_base()
    }

    /// Key that opened the insert, replayed by `.`.
    pub fn insert_kind(&self) -> char {
        self.repeat.insert_kind()
    }

    pub fn begin_insert(&mut self, kind: char, base: String) {
        self.repeat.begin_insert(kind, base);
    }

    pub fn clear_insert(&mut self) {
        self.repeat.clear_insert();
    }

    /// `c` deleted its motion: `Esc` records it as a repeatable change.
    pub fn begin_change(&mut self, motion: &str, count: usize, lines: bool) {
        self.repeat.begin_change(motion, count, lines);
    }

    pub fn change(&self) -> Option<&ChangeContext> {
        self.repeat.change()
    }

    /// Take the open `c`: `Esc` consumes it exactly once.
    pub fn take_change(&mut self) -> Option<ChangeContext> {
        self.repeat.take_change()
    }

    pub fn clear_change(&mut self) {
        self.repeat.clear_change();
    }

    // --- curswant ---------------------------------------------------

    /// Column `j`/`k` were asked to keep, when the line was shorter.
    pub fn curswant(&self) -> Option<usize> {
        self.curswant
    }

    pub fn set_curswant(&mut self, column: usize) {
        self.curswant = Some(column);
    }

    pub fn clear_curswant(&mut self) {
        self.curswant = None;
    }

    // --- half-typed command -----------------------------------------

    pub fn pending(&self) -> Option<char> {
        self.pending
    }

    pub fn set_pending(&mut self, key: Option<char>) {
        self.pending = key;
    }

    pub fn take_pending(&mut self) -> Option<char> {
        self.pending.take()
    }

    pub fn text_object(&self) -> Option<char> {
        self.text_object
    }

    pub fn set_text_object(&mut self, key: Option<char>) {
        self.text_object = key;
    }

    pub fn take_text_object(&mut self) -> Option<char> {
        self.text_object.take()
    }

    /// Drop a half-typed command: the pending key, its text object and the
    /// count. The mode is left alone.
    pub fn cancel_pending(&mut self) {
        self.pending = None;
        self.text_object = None;
        self.count.clear();
    }

    // --- count ------------------------------------------------------

    /// Feed the key just typed in Normal/Visual mode to the count. A single
    /// digit is taken, except `0`, which only extends an existing count so a
    /// bare `0` stays the `0` motion. Returns whether the key was consumed;
    /// anything else is left to the caller.
    pub fn accept_count_key(&mut self, key: &str) -> bool {
        let mut chars = key.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return false;
        };
        if !ch.is_ascii_digit() || (ch == '0' && self.count.is_empty()) {
            return false;
        }
        self.count.push(ch);
        true
    }

    pub fn has_count(&self) -> bool {
        !self.count.is_empty()
    }

    pub fn clear_count(&mut self) {
        self.count.clear();
    }

    /// Consume the typed digits: 1 when there were none, capped at 100.
    pub fn take_count(&mut self) -> usize {
        let count = self.count.parse::<usize>().unwrap_or(1).clamp(1, 100);
        self.count.clear();
        count
    }

    pub fn operator_count(&self) -> usize {
        self.operator_count
    }

    pub fn set_operator_count(&mut self, count: usize) {
        self.operator_count = count;
    }

    // --- registers --------------------------------------------------

    /// Text of the last yank or delete (the unnamed buffer `p` starts from).
    pub fn yank(&self) -> &str {
        &self.yank
    }

    /// Register named by `"x`, still to be consumed.
    pub fn register(&self) -> Option<char> {
        self.register
    }

    pub fn set_register(&mut self, name: Option<char>) {
        self.register = name;
    }

    pub fn take_register(&mut self) -> Option<char> {
        self.register.take()
    }

    pub fn register_prefix(&self) -> bool {
        self.register_prefix
    }

    pub fn begin_register_prefix(&mut self) {
        self.register_prefix = true;
    }

    pub fn clear_register_prefix(&mut self) {
        self.register_prefix = false;
    }

    pub fn read_register(&self, target: Option<char>) -> Option<Register> {
        self.registers.read(target)
    }

    /// Store deleted or yanked text and mirror it into the unnamed buffer.
    pub fn write_register(
        &mut self,
        target: Option<char>,
        text: String,
        linewise: bool,
        delete: bool,
    ) {
        if let Some(value) = self.registers.write(target, text, linewise, delete) {
            self.yank = value.text;
        }
    }

    /// Store a visual-block yank, keeping the rectangle shape for `p`.
    pub fn write_block_register(&mut self, target: Option<char>, text: String) {
        if let Some(value) = self.registers.write_block(target, text) {
            self.yank = value.text;
        }
    }

    // --- search -----------------------------------------------------

    pub fn search(&self) -> Option<&str> {
        self.search.as_deref()
    }

    pub fn search_forward(&self) -> bool {
        self.search_forward
    }

    pub fn ignore_case(&self) -> bool {
        self.ignore_case
    }

    pub fn set_ignore_case(&mut self, on: bool) {
        self.ignore_case = on;
    }

    /// Remember a `/`, `?`, `*` or `#` pattern together with its direction.
    pub fn remember_search(&mut self, pattern: String, forward: bool) {
        self.search = Some(pattern);
        self.search_forward = forward;
    }

    // --- command line -----------------------------------------------

    /// The `:`/`/`/`?` line: kind, typed text and the snapshot to restore.
    pub fn command(&self) -> &CommandLine {
        &self.command
    }

    /// `:`, `/` or `?` opened the line on `snapshot` at `cursor`.
    pub fn begin_command(&mut self, kind: char, snapshot: String, cursor: usize) {
        self.command.begin(kind, snapshot, cursor);
    }

    /// Drop the typed text; the line keeps its kind and its snapshot.
    pub fn clear_command(&mut self) {
        self.command.clear();
    }

    /// A printable key was typed into the line.
    pub fn push_command_char(&mut self, ch: char) {
        self.command.push(ch);
    }

    /// `Backspace` in the line. Returns `None` when the buffer was already empty.
    pub fn pop_command_char(&mut self) -> Option<char> {
        self.command.pop()
    }

    /// Trimmed command to run, clearing the line.
    pub fn take_command(&mut self) -> String {
        self.command.take_trimmed()
    }

    /// Queue a command that runs once its newline has been cleaned up.
    pub fn set_pending_command(&mut self, command: Option<String>) {
        self.command.set_pending(command);
    }

    /// The queued command, consumed once.
    pub fn take_pending_command(&mut self) -> Option<String> {
        self.command.take_pending()
    }

    /// `Enter` was pressed: the editor's newline must be undone first.
    pub fn begin_command_cleanup(&mut self) {
        self.command.begin_cleanup();
    }

    /// Whether the newline cleanup is due; it is cleared as it is reported.
    pub fn take_command_cleanup(&mut self) -> bool {
        self.command.take_cleanup()
    }

    // --- one-key prefixes and marks ----------------------------------

    /// Operator prefix waiting for its motion, if any.
    pub fn force(&self) -> Option<char> {
        self.prefixes.force()
    }

    pub fn set_force(&mut self, force: Option<char>) {
        self.prefixes.set_force(force);
    }

    /// Consume the forced motion shape: one operator consumes it.
    pub fn take_force(&mut self) -> Option<char> {
        self.prefixes.take_force()
    }

    pub fn clear_force(&mut self) {
        self.prefixes.clear_force();
    }

    /// An operator is waiting for the key after `g`.
    pub fn operator_g(&self) -> bool {
        self.prefixes.operator_g()
    }

    pub fn set_operator_g(&mut self, on: bool) {
        self.prefixes.set_operator_g(on);
    }

    /// Consume the `g` an operator is waiting on.
    pub fn take_operator_g(&mut self) -> bool {
        self.prefixes.take_operator_g()
    }

    /// An operator is waiting for an `f`/`F`/`t`/`T` character.
    pub fn pending_find(&self) -> Option<char> {
        self.prefixes.find()
    }

    pub fn set_pending_find(&mut self, key: Option<char>) {
        self.prefixes.set_find(key);
    }

    /// Consume the find prefix: the next key is the character to find.
    pub fn take_pending_find(&mut self) -> Option<char> {
        self.prefixes.take_find()
    }

    pub fn clear_pending_find(&mut self) {
        self.prefixes.clear_find();
    }

    /// Last `f`/`t` and its character, replayed by `;` and `,`.
    pub fn last_find(&self) -> Option<(char, char)> {
        self.prefixes.last_find()
    }

    /// Remember a completed find for `;` and `,`.
    pub fn remember_find(&mut self, command: char, ch: char) {
        self.prefixes.remember_find(command, ch);
    }

    /// Offset of mark `name`, if `m{name}` set one.
    pub fn mark(&self, name: char) -> Option<usize> {
        self.marks.get(name)
    }

    /// `m{name}`: point mark `name` at `offset`.
    pub fn set_mark(&mut self, name: char, offset: usize) {
        self.marks.set(name, offset);
    }

    /// Drop one mark, or every mark when no name is given.
    pub fn clear_mark(&mut self, name: Option<char>) {
        self.marks.clear(name);
    }

    /// The last letter typed was Cyrillic, so the next key maps as a Russian
    /// layout key.
    pub fn ru_layout(&self) -> bool {
        self.ru_layout
    }

    pub fn set_ru_layout(&mut self, on: bool) {
        self.ru_layout = on;
    }

    // --- undo / redo -------------------------------------------------

    /// Record `snapshot` as the state `u` returns to and drop the redo branch.
    pub fn push_undo(&mut self, snapshot: VimSnapshot) {
        self.undo.push_undo(snapshot);
    }

    /// Pop the state `u` restores, keeping `current` for `Ctrl-R`.
    pub fn take_undo(&mut self, current: VimSnapshot) -> Option<VimSnapshot> {
        self.undo.take_undo(current)
    }

    /// Pop the state `Ctrl-R` restores, keeping `current` for `u`.
    pub fn take_redo(&mut self, current: VimSnapshot) -> Option<VimSnapshot> {
        self.undo.take_redo(current)
    }

    /// Drop both stacks, e.g. when another note is opened.
    pub fn clear_history(&mut self) {
        self.undo.clear();
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Changes a `u` can still walk back, capped at [`UndoState::LIMIT`].
    pub fn undo_depth(&self) -> usize {
        self.undo.depth()
    }

    /// States `Ctrl-R` can still walk forward.
    pub fn redo_depth(&self) -> usize {
        self.undo.redo_depth()
    }

    /// Bytes of text the undo history holds; see [`UndoState::bytes`].
    pub fn undo_bytes(&self) -> usize {
        self.undo.bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_follows_the_vim_switch() {
        assert_eq!(VimState::new(true).mode(), VimMode::Normal);
        assert_eq!(VimState::new(false).mode(), VimMode::Insert);
        assert_eq!(VimState::default().operator_count(), 1);
        assert!(!VimState::default().has_count());
        assert!(VimState::default().search_forward());
    }

    #[test]
    fn mode_changes_and_cancel_pending() {
        let mut vim = VimState::new(true);
        vim.set_mode(VimMode::Visual);
        assert_eq!(vim.mode(), VimMode::Visual);
        assert_ne!(vim.mode(), VimMode::Insert);

        vim.set_pending(Some('d'));
        vim.set_text_object(Some('i'));
        assert!(vim.accept_count_key("3"));
        vim.cancel_pending();
        assert_eq!(vim.pending(), None);
        assert_eq!(vim.text_object(), None);
        assert!(!vim.has_count());
        assert_eq!(vim.mode(), VimMode::Visual, "cancel keeps the mode");

        vim.set_pending(Some('g'));
        assert_eq!(vim.take_pending(), Some('g'));
        assert_eq!(vim.take_pending(), None, "the pending key is consumed once");
        vim.set_text_object(Some('a'));
        assert_eq!(vim.take_text_object(), Some('a'));
    }

    #[test]
    fn count_builds_digit_by_digit() {
        let mut vim = VimState::new(true);
        assert!(!vim.accept_count_key("0"), "a leading 0 is a motion");
        assert!(!vim.has_count());

        assert!(vim.accept_count_key("2"));
        assert!(vim.has_count());
        assert!(vim.accept_count_key("0"));
        assert_eq!(vim.take_count(), 20);
        assert!(!vim.has_count());
        assert_eq!(vim.take_count(), 1, "no digits means one");

        vim.accept_count_key("9");
        vim.accept_count_key("9");
        vim.accept_count_key("9");
        assert_eq!(vim.take_count(), 100, "counts are capped");

        assert!(vim.accept_count_key("7"));
        vim.clear_count();
        assert_eq!(vim.take_count(), 1);

        assert!(!vim.accept_count_key("x"));
        assert!(!vim.has_count());
    }

    #[test]
    fn operator_count_survives_the_motion_count() {
        let mut vim = VimState::new(true);
        vim.set_operator_count(3);
        vim.accept_count_key("4");
        let total = vim.operator_count().max(1) * vim.take_count().max(1);
        assert_eq!(total, 12);
        vim.set_operator_count(1);
        assert_eq!(vim.operator_count(), 1);
    }

    #[test]
    fn register_round_trip_mirrors_the_unnamed_buffer() {
        let mut vim = VimState::new(true);
        vim.write_register(None, "line\n".into(), true, false);
        assert_eq!(vim.read_register(None).unwrap().text, "line\n");
        assert_eq!(vim.read_register(Some('0')).unwrap().text, "line\n");
        assert_eq!(vim.yank(), "line\n");

        vim.write_register(None, "x".into(), false, true);
        assert_eq!(vim.read_register(Some('-')).unwrap().text, "x");
        assert_eq!(vim.yank(), "x");

        vim.write_register(Some('a'), "one".into(), false, false);
        assert_eq!(vim.read_register(Some('a')).unwrap().text, "one");

        vim.write_register(Some('_'), "gone".into(), false, true);
        assert_eq!(
            vim.read_register(Some('_')),
            None,
            "black hole keeps nothing"
        );

        vim.write_block_register(Some('b'), "ab\ncd".into());
        assert!(vim.read_register(Some('b')).unwrap().blockwise);
        assert_eq!(vim.read_register(Some('b')).unwrap().text, "ab\ncd");
        assert_eq!(vim.yank(), "ab\ncd", "a block yank also fills the unnamed");
    }

    #[test]
    fn register_selection_is_consumed_once() {
        let mut vim = VimState::new(true);
        assert!(!vim.register_prefix());
        vim.begin_register_prefix();
        assert!(vim.register_prefix());
        vim.set_register(Some('a'));
        vim.clear_register_prefix();
        assert_eq!(vim.register(), Some('a'));
        assert_eq!(vim.take_register(), Some('a'));
        assert_eq!(vim.take_register(), None);
        assert_eq!(vim.register(), None);
    }

    #[test]
    fn search_remembers_pattern_and_direction() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.search(), None);
        assert!(vim.search_forward());
        assert!(!vim.ignore_case());

        vim.remember_search("needle".into(), false);
        assert_eq!(vim.search(), Some("needle"));
        assert!(!vim.search_forward());

        vim.remember_search("other".into(), true);
        assert_eq!(
            vim.search(),
            Some("other"),
            "a new pattern replaces the old one"
        );
        assert!(vim.search_forward());

        vim.set_ignore_case(true);
        assert!(vim.ignore_case());
        vim.set_ignore_case(false);
        assert!(!vim.ignore_case());
    }

    #[test]
    fn command_line_edits_and_clears_on_close() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.command().kind(), ':', "a fresh line is an ex command");
        assert_eq!(vim.command().prompt(), ":");

        vim.begin_command(':', "one\ntwo".to_owned(), 4);
        assert_eq!(vim.command().kind(), ':');
        assert_eq!(vim.command().snapshot(), "one\ntwo");
        assert_eq!(vim.command().cursor(), 4);
        assert_eq!(
            vim.command().prompt(),
            ":",
            "opening a line forgets the old text"
        );

        vim.push_command_char('w');
        vim.push_command_char('q');
        assert_eq!(vim.command().prompt(), ":wq");
        assert!(!vim.command().is_search());

        vim.pop_command_char();
        assert_eq!(vim.command().prompt(), ":w", "backspace takes one char");

        // Closing without running drops the text but keeps kind and snapshot:
        // the snapshot is restored after the close.
        vim.clear_command();
        assert_eq!(vim.command().prompt(), ":");
        assert_eq!(vim.command().snapshot(), "one\ntwo");
        assert_eq!(vim.command().cursor(), 4);

        // A search line keeps the produced characters and trims them away on
        // `Enter`, which also forgets the text.
        vim.begin_command('/', String::new(), 0);
        assert!(vim.command().is_search());
        vim.push_command_char('н');
        vim.push_command_char(' ');
        assert_eq!(vim.command().prompt(), "/н ");
        assert_eq!(vim.take_command(), "н", "the command is trimmed once");
        assert_eq!(vim.command().prompt(), "/", "and the text is gone");
        assert_eq!(vim.take_command(), "", "it cannot run twice");

        vim.pop_command_char();
        assert_eq!(
            vim.command().prompt(),
            "/",
            "backspace on an empty line is inert"
        );
    }

    #[test]
    fn command_line_pending_and_cleanup_are_consumed_once() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.take_pending_command(), None);
        assert!(!vim.take_command_cleanup(), "nothing to restore yet");

        vim.begin_command(':', "doc".to_owned(), 1);
        vim.push_command_char('w');
        let command = vim.take_command();
        assert_eq!(command, "w");
        vim.set_pending_command(Some(command));
        vim.begin_command_cleanup();

        assert!(vim.take_command_cleanup(), "the newline is cleaned up once");
        assert!(!vim.take_command_cleanup());
        assert_eq!(vim.take_pending_command(), Some("w".to_owned()));
        assert_eq!(vim.take_pending_command(), None);
        assert_eq!(
            vim.command().snapshot(),
            "doc",
            "the snapshot survives until the line reopens"
        );
    }

    #[test]
    fn prefix_is_set_and_consumed_once() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.force(), None);
        assert!(!vim.operator_g());
        assert_eq!(vim.pending_find(), None);

        vim.set_force(Some('V'));
        assert_eq!(vim.force(), Some('V'));
        assert_eq!(vim.take_force(), Some('V'), "`dvj` takes it");
        assert_eq!(vim.take_force(), None, "one motion consumes the force");
        assert_eq!(vim.force(), None);

        vim.set_operator_g(true);
        assert!(vim.operator_g());
        assert!(vim.take_operator_g(), "`dgg` takes the `g`");
        assert!(!vim.take_operator_g(), "the second motion sees no prefix");
        vim.set_operator_g(true);
        vim.set_operator_g(false);
        assert!(!vim.operator_g(), "escape clears it");

        vim.set_pending_find(Some('t'));
        assert_eq!(vim.pending_find(), Some('t'));
        assert_eq!(vim.take_pending_find(), Some('t'));
        assert_eq!(vim.take_pending_find(), None);
        vim.set_pending_find(Some('f'));
        vim.clear_pending_find();
        assert_eq!(vim.pending_find(), None);

        vim.set_force(Some('v'));
        vim.clear_force();
        assert_eq!(vim.force(), None);
    }

    #[test]
    fn mark_round_trips_and_survives_an_unrelated_prefix() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.mark('a'), None, "no mark before `ma`");

        vim.set_mark('a', 42);
        assert_eq!(vim.mark('a'), Some(42));
        vim.set_mark('b', 7);
        assert_eq!((vim.mark('a'), vim.mark('b')), (Some(42), Some(7)));

        // A mark is not a prefix: setting and consuming `g`, `f` and a forced
        // motion leaves the store alone.
        vim.set_operator_g(true);
        vim.take_operator_g();
        vim.set_pending_find(Some('f'));
        vim.take_pending_find();
        vim.set_force(Some('v'));
        vim.take_force();
        assert_eq!(vim.mark('a'), Some(42), "prefixes do not touch the marks");
        assert_eq!(vim.mark('b'), Some(7));

        vim.set_mark('a', 3);
        assert_eq!(vim.mark('a'), Some(3), "re-marking moves the mark");
        assert_eq!(vim.mark('b'), Some(7), "and leaves the others");
        assert_eq!(vim.mark('z'), None);

        vim.clear_mark(Some('a'));
        assert_eq!(vim.mark('a'), None);
        assert_eq!(vim.mark('b'), Some(7));
        vim.clear_mark(None);
        assert_eq!(vim.mark('b'), None, "no name clears every mark");
    }

    #[test]
    fn last_find_is_remembered_and_the_layout_switch_is_kept() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.last_find(), None);
        assert!(!vim.ru_layout());

        vim.remember_find('t', ';');
        assert_eq!(vim.last_find(), Some(('t', ';')));
        vim.remember_find('F', 'x');
        assert_eq!(
            vim.last_find(),
            Some(('F', 'x')),
            "a new find replaces the old"
        );

        vim.set_ru_layout(true);
        assert!(vim.ru_layout());
        vim.set_ru_layout(false);
        assert!(!vim.ru_layout());
    }

    #[test]
    fn visual_starts_collapsed_and_moves_only_the_head() {
        let mut vim = VimState::new(true);
        vim.enter_visual(7);
        assert_eq!(vim.mode(), VimMode::Visual);
        assert_eq!(vim.visual().anchor(), Some(7));
        assert_eq!(vim.visual().head(), 7);
        assert_eq!(vim.visual().last(), None, "a live selection is not `last`");

        vim.set_visual_head(3);
        assert_eq!(vim.visual().anchor(), Some(7), "a move keeps the anchor");
        assert_eq!(vim.visual().head(), 3);
        assert_eq!(vim.visual().last(), None);
    }

    #[test]
    fn selection_sync_keeps_the_pair_as_given() {
        // Backwards selections are legal: the head is left of the anchor.
        let mut vim = VimState::new(true);
        vim.set_visual_selection(9, 2);
        assert_eq!(vim.visual().anchor(), Some(9));
        assert_eq!(vim.visual().head(), 2);

        vim.set_visual_selection(4, 4);
        assert_eq!(vim.visual().anchor(), Some(4));
        assert_eq!(vim.visual().head(), 4);
    }

    #[test]
    fn leaving_visual_remembers_the_pair_and_returns_to_normal() {
        let mut vim = VimState::new(true);
        vim.enter_visual(4);
        vim.set_visual_head(11);
        vim.leave_visual(VimMode::Visual);
        assert_eq!(vim.mode(), VimMode::Normal);
        assert_eq!(vim.visual().anchor(), None);
        assert_eq!(
            vim.visual().head(),
            11,
            "the head survives for the next `v`"
        );
        assert_eq!(vim.visual().last(), Some((4, 11, VimMode::Visual)));

        // A second escape has no anchor to remember and must not wipe `gv`.
        vim.leave_visual(VimMode::Visual);
        assert_eq!(vim.visual().last(), Some((4, 11, VimMode::Visual)));
    }

    #[test]
    fn visual_line_and_block_modes_carry_their_targets() {
        let mut vim = VimState::new(true);
        vim.enter_visual_line(10, 30);
        assert_eq!(vim.mode(), VimMode::VisualLine);
        assert_eq!(vim.visual().anchor(), Some(10));
        assert_eq!(vim.visual().line_target(), 30);

        vim.set_visual_line_target(41);
        assert_eq!(vim.visual().line_target(), 41);

        vim.enter_visual_block((2, 5));
        assert_eq!(vim.mode(), VimMode::VisualBlock);
        assert_eq!(vim.visual().block_anchor(), Some((2, 5)));
        assert_eq!(vim.visual().block_head(), Some((2, 5)));

        // The head above and left of the anchor still yields a rectangle.
        vim.set_visual_block_head((4, 1));
        assert_eq!(vim.visual().block_bounds(), Some((2, 4, 1, 5)));

        vim.swap_visual_block_ends();
        assert_eq!(vim.visual().block_anchor(), Some((4, 1)));
        assert_eq!(vim.visual().block_head(), Some((2, 5)));
        assert_eq!(vim.visual().block_bounds(), Some((2, 4, 1, 5)));
    }

    #[test]
    fn leaving_block_mode_remembers_its_offsets() {
        let mut vim = VimState::new(true);
        vim.enter_visual_block((0, 0));
        vim.set_visual_block_head((1, 3));
        vim.leave_visual_block(Some((0, 9)));
        assert_eq!(vim.mode(), VimMode::Normal);
        assert_eq!(vim.visual().block_anchor(), None);
        assert_eq!(vim.visual().block_head(), None);
        assert_eq!(vim.visual().last(), Some((0, 9, VimMode::VisualBlock)));

        // Without corners there is no pair to remember.
        let mut vim = VimState::new(true);
        vim.leave_visual_block(None);
        assert_eq!(vim.mode(), VimMode::Normal);
        assert_eq!(vim.visual().last(), None);
    }

    #[test]
    fn restore_visual_puts_the_pair_and_mode_back() {
        let mut vim = VimState::new(true);
        vim.enter_visual(1);
        vim.set_visual_head(8);
        vim.leave_visual(VimMode::Visual);

        let (anchor, head, mode) = vim.visual().last().unwrap();
        vim.restore_visual(anchor, head, mode);
        assert_eq!(vim.mode(), VimMode::Visual);
        assert_eq!(vim.visual().anchor(), Some(1));
        assert_eq!(vim.visual().head(), 8);
        assert_eq!(
            vim.visual().line_target(),
            8,
            "linewise mode reuses the head as its target"
        );

        vim.restore_visual(3, 6, VimMode::VisualLine);
        assert_eq!(vim.mode(), VimMode::VisualLine);
        assert_eq!(vim.visual().anchor(), Some(3));
        assert_eq!(vim.visual().line_target(), 6);
    }

    #[test]
    fn block_insert_records_text_and_offsets() {
        let mut vim = VimState::new(true);
        vim.enter_visual_block((0, 0));
        vim.begin_visual_block_insert(vec![3, 9]);
        assert_eq!(vim.visual_block_insert(), Some(&[3usize, 9][..]));
        assert_eq!(vim.visual().block_typed(), "");
        assert_eq!(vim.visual().block_anchor(), None, "typing drops the box");
        assert_eq!(vim.visual().block_head(), None);

        vim.record_visual_block_input(vec![4, 10], "x");
        vim.record_visual_block_input(vec![5, 11], "y");
        assert_eq!(vim.visual_block_insert(), Some(&[5usize, 11][..]));
        assert_eq!(vim.visual().block_typed(), "xy");

        vim.record_visual_block_backspace(vec![4, 10]);
        assert_eq!(vim.visual().block_typed(), "x", "backspace takes one char");

        let (typed, offsets) = vim.finish_visual_block_insert();
        assert_eq!(typed, "x");
        assert_eq!(offsets, vec![4, 10]);
        assert_eq!(vim.visual_block_insert(), None, "the insert is over");
        assert_eq!(vim.visual().block_typed(), "");
        assert_eq!(
            vim.finish_visual_block_insert(),
            (String::new(), Vec::new()),
            "finishing twice must not resurrect the text"
        );
    }

    #[test]
    fn toggling_vim_off_drops_only_the_anchor() {
        let mut vim = VimState::new(true);
        vim.enter_visual(2);
        vim.set_visual_head(7);
        vim.clear_visual_anchor();
        assert_eq!(vim.visual().anchor(), None);
        assert_eq!(vim.visual().head(), 7);
        assert_eq!(
            vim.visual().last(),
            None,
            "clearing through `set_vim` records no `gv` pair"
        );
    }

    #[test]
    fn curswant_is_remembered_until_the_cursor_moves() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.curswant(), None, "a fresh session wants no column yet");

        vim.set_curswant(12);
        assert_eq!(vim.curswant(), Some(12));
        vim.set_curswant(0);
        assert_eq!(vim.curswant(), Some(0), "column zero is a real want");

        vim.clear_curswant();
        assert_eq!(vim.curswant(), None);
    }

    #[test]
    fn repeat_starts_empty_and_records_the_last_change() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.last_repeat(), None, "nothing to repeat yet");
        assert_eq!(vim.insert_base(), "");
        assert_eq!(vim.insert_kind(), 'i');
        assert!(!vim.replaying());
        assert!(vim.change().is_none() && vim.take_change().is_none());

        vim.record_repeat(VimRepeat::Join { count: 3 });
        assert_eq!(vim.last_repeat(), Some(&VimRepeat::Join { count: 3 }));
        vim.record_repeat(VimRepeat::Paste {
            register: Some('a'),
            before: true,
            count: 2,
        });
        assert_eq!(
            vim.last_repeat(),
            Some(&VimRepeat::Paste {
                register: Some('a'),
                before: true,
                count: 2,
            }),
            "a newer change replaces the old one"
        );
    }

    #[test]
    fn replaying_hands_out_a_copy_and_is_cleared_by_a_new_change() {
        let mut vim = VimState::new(true);
        assert_eq!(
            vim.begin_replay(),
            None,
            "no change means nothing to replay"
        );
        assert!(!vim.replaying(), "a refused replay does not start one");

        vim.record_repeat(VimRepeat::Toggle { count: 4 });
        assert_eq!(vim.begin_replay(), Some(VimRepeat::Toggle { count: 4 }));
        assert!(vim.replaying());
        assert_eq!(
            vim.last_repeat(),
            Some(&VimRepeat::Toggle { count: 4 }),
            "beginning a replay keeps the change for the next `.`"
        );

        vim.record_repeat(VimRepeat::Join { count: 1 });
        assert!(
            !vim.replaying(),
            "a freshly recorded change ends the replay"
        );

        vim.record_repeat(VimRepeat::Toggle { count: 2 });
        vim.begin_replay();
        vim.finish_replay();
        assert!(!vim.replaying());
    }

    #[test]
    fn insert_context_keeps_its_base_and_kind_until_cleared() {
        let mut vim = VimState::new(true);
        vim.begin_insert('o', "one\ntwo".to_owned());
        assert_eq!(vim.insert_base(), "one\ntwo");
        assert_eq!(vim.insert_kind(), 'o');

        vim.begin_insert('R', "one".to_owned());
        assert_eq!(vim.insert_base(), "one", "a new insert replaces the base");
        assert_eq!(vim.insert_kind(), 'R');

        vim.clear_insert();
        assert_eq!(vim.insert_base(), "", "no stale offset survives the clear");
        assert_eq!(vim.insert_kind(), 'i');
    }

    #[test]
    fn change_context_is_consumed_once_and_leaves_replay_safe() {
        let mut vim = VimState::new(true);
        vim.record_repeat(VimRepeat::DeleteLines {
            operator: 'd',
            count: 1,
        });
        vim.begin_insert('i', "document".to_owned());
        vim.begin_change("w", 2, false);

        let change = vim.take_change().expect("the change is open");
        assert_eq!(change.motion(), "w");
        assert_eq!(change.count(), 2);
        assert!(!change.lines());
        assert_eq!(
            change,
            ChangeContext {
                motion: "w".to_owned(),
                count: 2,
                lines: false,
            }
        );
        assert!(vim.take_change().is_none(), "`Esc` consumes it once");

        // Linewise changes carry their shape.
        vim.begin_change("", 3, true);
        let change = vim.take_change().expect("the change is open");
        assert_eq!(change.motion(), "");
        assert_eq!(change.count(), 3);
        assert!(change.lines());

        // Dropping the context and the insert base must not panic or leave an
        // offset behind: the recorded repeat still replays.
        vim.begin_change("l", 1, false);
        vim.clear_change();
        assert!(vim.take_change().is_none());
        vim.clear_insert();
        assert_eq!(vim.insert_base(), "");
        assert_eq!(
            vim.begin_replay(),
            Some(VimRepeat::DeleteLines {
                operator: 'd',
                count: 1,
            }),
            "clearing the change context leaves the repeat intact"
        );
        assert!(vim.replaying());
        vim.finish_replay();
    }

    fn snapshot(text: &str, cursor: usize) -> VimSnapshot {
        VimSnapshot::new(text.to_owned(), cursor)
    }

    #[test]
    fn undo_then_redo_round_trips_the_buffer() {
        let mut vim = VimState::new(true);
        assert!(!vim.can_undo() && !vim.can_redo());
        assert_eq!(vim.undo_depth(), 0);
        assert_eq!(vim.redo_depth(), 0);

        vim.push_undo(snapshot("one", 3));
        assert!(vim.can_undo());
        assert_eq!(vim.undo_depth(), 1);

        // `u`: the current buffer goes to the redo stack, the old one comes
        // back with its own cursor.
        let previous = vim.take_undo(snapshot("two", 1)).expect("one step back");
        let (text, cursor) = previous.into_parts();
        assert_eq!((text.as_str(), cursor), ("one", 3));
        assert!(!vim.can_undo(), "the only change was consumed");
        assert!(vim.can_redo());
        assert_eq!(vim.redo_depth(), 1);

        // `Ctrl-R`: the same round trip forwards again.
        let next = vim.take_redo(snapshot("one", 3)).expect("one step forward");
        let (text, cursor) = next.into_parts();
        assert_eq!((text.as_str(), cursor), ("two", 1));
        assert!(vim.can_undo(), "redo leaves a state `u` returns to");
        assert_eq!(vim.undo_depth(), 1);
        assert!(!vim.can_redo());
    }

    #[test]
    fn a_new_change_drops_the_redo_branch() {
        let mut vim = VimState::new(true);
        vim.push_undo(snapshot("one", 0));
        vim.push_undo(snapshot("two", 0));
        vim.take_undo(snapshot("three", 0)).expect("one step back");
        assert!(vim.can_redo());

        vim.push_undo(snapshot("three, edited", 0));
        assert!(
            !vim.can_redo(),
            "a change made after an undo ends the redo branch"
        );
        assert_eq!(vim.redo_depth(), 0);
        assert_eq!(vim.undo_depth(), 2);
        assert_eq!(
            vim.take_undo(snapshot("later", 0))
                .map(VimSnapshot::into_parts),
            Some(("three, edited".to_owned(), 0)),
            "the new change is the next one `u` walks back over"
        );
    }

    #[test]
    fn the_undo_stack_forgets_the_oldest_change_at_the_limit() {
        let mut vim = VimState::new(true);
        for step in 0..UndoState::LIMIT + 5 {
            vim.push_undo(snapshot(&format!("step {step}"), step));
        }
        assert_eq!(vim.undo_depth(), UndoState::LIMIT, "the limit holds");

        // Walk all the way back: the last reachable text is the fifth step,
        // because the five oldest changes fell off the stack.
        let mut reached = String::new();
        while let Some(previous) = vim.take_undo(snapshot("current", 0)) {
            reached = previous.into_parts().0;
        }
        assert_eq!(reached, "step 5");
    }

    #[test]
    fn empty_history_is_inert() {
        let mut vim = VimState::new(true);
        assert_eq!(vim.take_undo(snapshot("doc", 0)), None);
        assert_eq!(vim.take_redo(snapshot("doc", 0)), None);
        assert!(
            !vim.can_undo() && !vim.can_redo(),
            "a refused undo starts no history"
        );
        assert_eq!(vim.undo_depth(), 0);
        assert_eq!(vim.redo_depth(), 0);

        vim.clear_history();
        assert!(!vim.can_undo() && !vim.can_redo());
    }

    #[test]
    fn a_repeated_text_is_not_pushed_twice() {
        let mut vim = VimState::new(true);
        vim.push_undo(snapshot("same", 2));
        vim.push_undo(snapshot("same", 9));
        assert_eq!(vim.undo_depth(), 1, "one document, one undo step");

        // Even a skipped push drops the redo branch: a new change is a new
        // change, whatever the stack already holds.
        vim.take_undo(snapshot("later", 0)).expect("one step back");
        assert!(vim.can_redo());
        vim.push_undo(snapshot("same", 4));
        assert_eq!(vim.undo_depth(), 1);
        assert!(!vim.can_redo());

        vim.push_undo(snapshot("other", 0));
        assert_eq!(vim.undo_depth(), 2, "different text is a new step");
    }

    #[test]
    fn undo_round_trips_an_edit_sequence_byte_for_byte() {
        let start = "# Заметка\n\nЁж и ёлка — текст на кириллице.\n";
        // Four shapes of a stored delta: an insertion at the very start (no
        // shared prefix), one in the middle, a replacement of a two-byte
        // character whose lead byte matches ("ё" → "я"), and one whose tail
        // matches except for the inserted byte.
        let edits = [
            ("# ", "# Новый "),
            ("Ёж", "Ёжик"),
            ("ёлка", "ялка"),
            ("кириллице", "кириллице!"),
        ];

        // States pushed before each edit, with the cursor at the edit start —
        // exactly what `vim_push_undo` hands over.
        let mut states = Vec::new();
        let mut current = start.to_owned();
        for (needle, replacement) in edits {
            let at = current.find(needle).expect("fixture needle");
            states.push((current.clone(), at));
            current = current.replacen(needle, replacement, 1);
        }
        let final_text = current;

        let mut vim = VimState::new(true);
        for (text, cursor) in &states {
            vim.push_undo(VimSnapshot::new(text.clone(), *cursor));
        }
        assert_eq!(vim.undo_depth(), states.len(), "one step per edit");
        assert!(
            vim.undo_bytes() < start.len() * (states.len() + 1),
            "older steps are deltas, not buffers: {} bytes for {} steps",
            vim.undo_bytes(),
            states.len()
        );

        // Walk back from the edited document: every press must restore the
        // exact bytes and cursor of the pre-edit state, down to the start.
        let mut rebuilt = Vec::new();
        let mut current = final_text.clone();
        while let Some(previous) = vim.take_undo(VimSnapshot::new(current.clone(), 0)) {
            let (text, cursor) = previous.into_parts();
            current = text.clone();
            rebuilt.push((text, cursor));
        }
        let mut expected = states.clone();
        expected.reverse();
        assert_eq!(
            rebuilt, expected,
            "undo rebuilds every state byte for byte, cursors included"
        );
        assert_eq!(current, start, "the last press lands on the original text");

        // And forward again: the redo branch rebuilds the same states, so the
        // document ends where the walk started.
        let mut forward = Vec::new();
        while let Some(next) = vim.take_redo(VimSnapshot::new(current.clone(), 0)) {
            let (text, _) = next.into_parts();
            current = text.clone();
            forward.push(text);
        }
        let mut expected_forward: Vec<String> = states
            .iter()
            .skip(1)
            .map(|(text, _)| text.clone())
            .collect();
        expected_forward.push(final_text.clone());
        assert_eq!(forward, expected_forward, "redo rebuilds the same states");
        assert_eq!(current, final_text, "the document ends where it started");
    }

    #[test]
    fn a_delta_never_cuts_a_character_in_half() {
        // "ё" and "я" share their lead byte, "А" and "ѐ" their trailing byte:
        // a byte-wise cut would land inside a two-byte character and the
        // rebuild would slice a `str` off a boundary.
        let pairs = [("Ёж и ёлка", "Ёж и ялка"), ("слово А", "слово ѐ")];
        for (older, newer) in pairs {
            let mut vim = VimState::new(true);
            vim.push_undo(snapshot(older, older.len()));
            vim.push_undo(snapshot(newer, newer.len()));
            // The first step back hands out the newer copy; the second one
            // rebuilds `older` from the delta cut against it, which is where a
            // cut inside a character would slice a `str` off its boundary.
            let first = vim.take_undo(snapshot("now", 0)).expect("one step back");
            assert_eq!(first.into_parts(), (newer.to_owned(), newer.len()));
            let second = vim.take_undo(snapshot("now", 0)).expect("two steps back");
            assert_eq!(
                second.into_parts(),
                (older.to_owned(), older.len()),
                "{older:?} → {newer:?} round-trips"
            );
        }
    }

    #[test]
    fn a_delta_handles_empty_and_prefix_only_copies() {
        // The ends of the prefix/suffix model: a snapshot of an empty document,
        // a document that is a strict prefix of the one above it, and one that
        // only grew at the front.
        let steps = ["", "a", "abc", "abcdef", "abc", "xabc"];
        let mut vim = VimState::new(true);
        for text in steps {
            vim.push_undo(snapshot(text, text.len()));
        }
        let mut reached = Vec::new();
        while let Some(previous) = vim.take_undo(snapshot("now", 0)) {
            reached.push(previous.into_parts().0);
        }
        let expected: Vec<String> = steps.iter().rev().map(|text| (*text).to_owned()).collect();
        assert_eq!(reached, expected, "every step of the chain round-trips");
    }

    #[test]
    fn a_small_note_keeps_all_hundred_steps() {
        // ~1 KB, one byte different per step: the byte budget is far away, so
        // the step count is what bounds the history.
        let base = "## Раздел\n\nтекст заметки, кириллица и латиница.\n".repeat(20);
        let pushes = UndoState::LIMIT + 5;
        let mut vim = VimState::new(true);
        for step in 0..pushes {
            vim.push_undo(snapshot(&format!("{base}{step:03}"), step));
        }
        assert_eq!(vim.undo_depth(), UndoState::LIMIT, "the full depth is kept");
        assert!(vim.undo_bytes() < UndoState::BYTES, "under the budget");
        assert!(
            vim.undo_bytes() < base.len() * 2,
            "the history holds about one buffer, not one per step: {} bytes",
            vim.undo_bytes()
        );

        // All 100 kept steps replay exactly, newest first.
        for step in (5..pushes).rev() {
            let previous = vim
                .take_undo(snapshot("current", 0))
                .unwrap_or_else(|| panic!("step {step} must replay"));
            assert_eq!(
                previous.into_parts(),
                (format!("{base}{step:03}"), step),
                "step {step} replays back exactly"
            );
        }
        assert!(
            vim.take_undo(snapshot("current", 0)).is_none(),
            "only the evicted steps are gone"
        );
    }

    /// A step that shares nothing with the one above it, so its delta is as
    /// large as the document: how a budget-exceeding history is built without
    /// rewriting a real note.
    fn disjoint(step: usize, size: usize) -> String {
        String::from_utf8(vec![b'a' + step as u8; size]).expect("ASCII is valid UTF-8")
    }

    #[test]
    fn the_byte_budget_evicts_the_oldest_steps() {
        const SIZE: usize = 1024 * 1024;
        let mut vim = VimState::new(true);
        for step in 0..10 {
            vim.push_undo(VimSnapshot::new(disjoint(step, SIZE), step));
        }
        // Every step rewrote the whole megabyte, so the budget — not `LIMIT` —
        // is what bounds the history.
        assert_eq!(vim.undo_bytes(), UndoState::BYTES, "trimmed to the budget");
        assert_eq!(vim.undo_depth(), UndoState::BYTES / SIZE, "eight steps fit");
        assert!(vim.undo_depth() < UndoState::LIMIT);

        // The evicted steps are the oldest, and what is left still rebuilds.
        for step in (2..10).rev() {
            let previous = vim
                .take_undo(snapshot("current", 0))
                .unwrap_or_else(|| panic!("step {step} must replay"));
            let (text, cursor) = previous.into_parts();
            assert_eq!(cursor, step, "the cursor comes back with its step");
            assert!(
                text.len() == SIZE && text.bytes().all(|byte| byte == b'a' + step as u8),
                "step {step} rebuilt from its delta, byte for byte"
            );
        }
        assert!(
            vim.take_undo(snapshot("current", 0)).is_none(),
            "the two evicted steps are gone"
        );
        assert_eq!(vim.undo_bytes(), 0, "popping frees the accounted bytes");
    }

    #[test]
    fn a_note_larger_than_the_budget_still_undoes_once() {
        let mut vim = VimState::new(true);
        vim.push_undo(VimSnapshot::new(disjoint(0, UndoState::BYTES + 1024), 5));
        assert_eq!(vim.undo_depth(), 1, "the newest step always stays");
        assert!(vim.undo_bytes() > UndoState::BYTES);

        let previous = vim
            .take_undo(snapshot("shorter", 0))
            .expect("one step back");
        let (text, cursor) = previous.into_parts();
        assert_eq!(cursor, 5);
        assert!(text.len() > UndoState::BYTES, "the whole note came back");
    }

    #[test]
    fn the_redo_branch_is_cleared_by_the_next_push() {
        let mut vim = VimState::new(true);
        vim.push_undo(snapshot("alpha", 0));
        vim.push_undo(snapshot("alpha beta", 0));

        let back = vim
            .take_undo(snapshot("alpha beta gamma", 2))
            .expect("one step back");
        assert_eq!(back.into_parts(), ("alpha beta".to_owned(), 0));
        assert_eq!(vim.redo_depth(), 1, "the state `u` left is redoable");

        vim.push_undo(snapshot("alpha, edited", 0));
        assert!(!vim.can_redo(), "a change after an undo ends the branch");
        assert_eq!(vim.redo_depth(), 0);
        assert_eq!(vim.undo_depth(), 2);
    }
}
