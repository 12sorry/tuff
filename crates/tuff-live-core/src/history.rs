//! UI-agnostic undo/redo snapshot stack with time-based edit grouping.

use std::ops::Range;
use std::time::{Duration, Instant};

const DEFAULT_HISTORY_LIMIT: usize = 200;
const DEFAULT_GROUP_WINDOW: Duration = Duration::from_millis(500);

/// Saved document text and selection state for undo/redo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySnapshot {
    pub text: String,
    pub selection: Range<usize>,
    pub reversed: bool,
}

/// Bounded undo/redo stack that groups rapid consecutive edits.
#[derive(Clone, Debug)]
pub struct EditHistory {
    undo_stack: Vec<HistorySnapshot>,
    redo_stack: Vec<HistorySnapshot>,
    last_history_at: Option<Instant>,
    limit: usize,
    group_window: Duration,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl EditHistory {
    /// Construct a new history stack with default limit (200) and grouping window (500 ms).
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_history_at: None,
            limit: DEFAULT_HISTORY_LIMIT,
            group_window: DEFAULT_GROUP_WINDOW,
        }
    }

    /// Drop all undo/redo entries and reset edit grouping.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_history_at = None;
    }

    /// Reset the grouping timer so the next edit always records a new snapshot.
    pub fn reset_group(&mut self) {
        self.last_history_at = None;
    }

    /// Record `current` before applying an edit.
    ///
    /// When `force` is `false`, edits occurring within the grouping window coalesce
    /// onto the previous snapshot.
    pub fn record(&mut self, current: HistorySnapshot, force: bool) {
        let now = Instant::now();
        let should_push = force
            || self.undo_stack.is_empty()
            || self
                .last_history_at
                .is_none_or(|at| now.duration_since(at) > self.group_window);
        if should_push {
            self.undo_stack.push(current);
            if self.undo_stack.len() > self.limit {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
        self.last_history_at = if force { None } else { Some(now) };
    }

    /// Pop the previous snapshot for undo, pushing `current` onto the redo stack.
    pub fn undo(&mut self, current: HistorySnapshot) -> Option<HistorySnapshot> {
        let prev = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        if self.redo_stack.len() > self.limit {
            self.redo_stack.remove(0);
        }
        Some(prev)
    }

    /// Pop the next snapshot for redo, pushing `current` onto the undo stack.
    pub fn redo(&mut self, current: HistorySnapshot) -> Option<HistorySnapshot> {
        let next = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        if self.undo_stack.len() > self.limit {
            self.undo_stack.remove(0);
        }
        Some(next)
    }
}
