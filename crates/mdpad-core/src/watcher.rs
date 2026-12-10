//! File watcher for the vault root.
//!
//! One recursive `notify` watch turns external edits into a tree update, so
//! the sidebar follows Obsidian, git or a sync client without anyone pressing
//! «Обновить». Three threads are involved and none of them is the UI one:
//!
//! * notify's own event thread runs the callback, which only filters a path by
//!   name ([`vault::affects_tree`]) and pushes it into a channel — a `stat` or
//!   a tree walk there would stall the inotify read loop;
//! * a debounce thread drains that channel, waits for a quiet period and hands
//!   at most one batch to the UI (see [`Debounce`]);
//! * the UI thread awaits that batch through [`Wakeup`], a waker shared with
//!   the debounce thread, and applies it with the same point mutations the
//!   file operations use.
//!
//! What the watcher deliberately does not do: open, re-read or write the open
//! note. An external edit to it still reaches the buffer only through the
//! existing `file_stamp`/`conflict` path.
//!
//! Idle cost: one inotify descriptor per watched folder, one thread blocked in
//! `recv`, one foreground task parked on a waker, and no timers at all — the
//! process sleeps until the kernel has something to say.

use std::collections::BTreeSet;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::vault;

/// How long the events have to stop before a batch is handed over. A save
/// from another editor, a `git checkout` or a folder move all arrive as
/// several events within a few milliseconds.
const QUIET: Duration = Duration::from_millis(200);
/// Longest a path may wait while a burst keeps growing, so a writer that never
/// pauses (a sync client, a build) cannot starve the tree.
const MAX_DELAY: Duration = Duration::from_secs(1);

/// A message to the debounce thread.
enum Signal {
    /// Something under the vault changed.
    Path(PathBuf),
    /// Stop: the owner is going away.
    Stop,
}

/// Events that arrived and are waiting for the UI thread.
struct Shared {
    pending: Mutex<Vec<PathBuf>>,
    /// Shared by reference with the drain task, which must be able to wait for
    /// a wake even after the watcher itself is gone.
    wake: Arc<Wakeup>,
}

impl Shared {
    fn publish(&self, batch: Vec<PathBuf>) {
        lock(&self.pending).extend(batch);
        self.wake.wake();
    }
}

/// One recursive watch on a vault root, plus the thread that debounces it.
///
/// Dropping it stops the watch and joins the thread, so a closed window leaves
/// no watcher behind.
pub struct VaultWatcher {
    watcher: Option<RecommendedWatcher>,
    stop: Option<Sender<Signal>>,
    thread: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
}

impl VaultWatcher {
    /// Watch `root` recursively until the returned value is dropped.
    ///
    /// The watch itself is set up on this thread (one inotify call), every
    /// event afterwards is handled elsewhere.
    pub fn start(root: &Path) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let watched = root.to_path_buf();
        let callback_sender = sender.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else {
                    return;
                };
                // Reads and handle closes say nothing about what the tree lists.
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                for path in &event.paths {
                    if vault::affects_tree(&watched, path) {
                        let _ = callback_sender.send(Signal::Path(path.clone()));
                    }
                }
            })
            .map_err(|error| io::Error::other(error.to_string()))?;
        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|error| io::Error::other(error.to_string()))?;

        let shared = Arc::new(Shared {
            pending: Mutex::new(Vec::new()),
            wake: Arc::new(Wakeup::default()),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("mdpad-vault-watch".to_owned())
            .spawn(move || run(receiver, thread_shared))?;

        Ok(Self {
            watcher: Some(watcher),
            stop: Some(sender),
            thread: Some(thread),
            shared,
        })
    }

    /// Paths that changed since the last call, sorted and deduplicated.
    ///
    /// Empty when nothing happened — the caller can call this on every wake.
    pub fn take_pending(&self) -> Vec<PathBuf> {
        let batch: BTreeSet<PathBuf> = std::mem::take(&mut *lock(&self.shared.pending))
            .into_iter()
            .collect();
        batch.into_iter().collect()
    }

    /// Handle for the task that drains [`Self::take_pending`].
    ///
    /// It outlives the watcher on purpose: the wake in `Drop` is what lets
    /// that task notice the watcher is gone and finish.
    pub fn wakeup(&self) -> Arc<Wakeup> {
        Arc::clone(&self.shared.wake)
    }
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        // First stop the source, then wake the debounce thread out of its
        // blocking receive. `notify` shuts its event thread down
        // asynchronously, so its channel could stay alive for a while — an
        // explicit `Stop` is what makes the join immediate.
        self.watcher = None;
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(Signal::Stop);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // Let the UI task run one last time; it finds no watcher and exits.
        self.shared.wake.wake();
    }
}

/// The debounce thread: collect, wait for quiet, publish one batch.
fn run(receiver: Receiver<Signal>, shared: Arc<Shared>) {
    let mut debounce = Debounce::default();
    loop {
        let signal = match debounce.deadline() {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                match receiver.recv_timeout(wait) {
                    Ok(signal) => Some(signal),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Nothing pending: sleep until the first event, no polling.
            None => match receiver.recv() {
                Ok(signal) => Some(signal),
                Err(_) => break,
            },
        };
        match signal {
            Some(Signal::Path(path)) => debounce.push(path, Instant::now()),
            Some(Signal::Stop) => break,
            None => {
                if let Some(batch) = debounce.take(Instant::now()) {
                    shared.publish(batch);
                }
            }
        }
    }
}

/// Which events belong in one batch, and when that batch is ready.
///
/// It owns no channel and no clock — every `Instant` comes from the caller —
/// so the collapse rule is tested without sleeping.
#[derive(Default)]
struct Debounce {
    pending: BTreeSet<PathBuf>,
    /// Arrival of the oldest pending path.
    first: Option<Instant>,
    /// Arrival of the newest event.
    last: Option<Instant>,
}

impl Debounce {
    fn push(&mut self, path: PathBuf, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
        self.pending.insert(path);
    }

    /// When the batch is due: a quiet period after the newest event, but no
    /// later than `MAX_DELAY` after the oldest pending path.
    fn deadline(&self) -> Option<Instant> {
        let (first, last) = (self.first?, self.last?);
        Some((last + QUIET).min(first + MAX_DELAY))
    }

    /// The batch, once its deadline has passed. `None` while the burst is
    /// still going or nothing is pending at all.
    fn take(&mut self, now: Instant) -> Option<Vec<PathBuf>> {
        if now < self.deadline()? {
            return None;
        }
        self.first = None;
        self.last = None;
        Some(std::mem::take(&mut self.pending).into_iter().collect())
    }
}

/// A one-shot "something is ready" flag shared with another thread.
///
/// The flag is set before the waker is taken, and the waker is stored before
/// the flag is read, so whichever side runs second always sees the first.
#[derive(Default)]
pub struct Wakeup {
    ready: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl Wakeup {
    /// Resolves on the next wake, immediately if one happened since the last
    /// wait. Wakes that pile up collapse into one.
    pub fn wait(&self) -> Wait<'_> {
        Wait { wakeup: self }
    }

    fn wake(&self) {
        self.ready.store(true, Ordering::Release);
        if let Some(waker) = lock(&self.waker).take() {
            waker.wake();
        }
    }
}

/// Future returned by [`Wakeup::wait`].
pub struct Wait<'a> {
    wakeup: &'a Wakeup,
}

impl Future for Wait<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut slot = lock(&self.wakeup.waker);
        if self.wakeup.ready.swap(false, Ordering::AcqRel) {
            return Poll::Ready(());
        }
        *slot = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// Locking that survives a panic on the other side: a poisoned queue must not
/// turn a file change into a crash of the editor.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(entries: &[&str]) -> Vec<PathBuf> {
        entries.iter().map(PathBuf::from).collect()
    }

    /// A burst — one save from another editor, a folder move, a `git
    /// checkout` — is one batch, taken a quiet period after its last event.
    #[test]
    fn a_burst_collapses_into_one_batch() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        for step in 0..40u64 {
            let path = format!("/vault/note-{}.md", step % 3);
            debounce.push(PathBuf::from(path), start + Duration::from_millis(step * 5));
        }
        let last = start + Duration::from_millis(39 * 5);
        assert_eq!(debounce.deadline(), Some(last + QUIET));

        let early = last + QUIET - Duration::from_millis(1);
        assert!(debounce.take(early).is_none(), "a burst is still going");

        assert_eq!(
            debounce.take(last + QUIET),
            Some(paths(&[
                "/vault/note-0.md",
                "/vault/note-1.md",
                "/vault/note-2.md"
            ])),
            "one batch, each path once, in a stable order"
        );
        assert_eq!(debounce.deadline(), None, "nothing left to wait for");
        assert!(
            debounce.take(last + QUIET).is_none(),
            "the batch is handed over once"
        );
    }

    /// A writer that never pauses must not postpone the update for ever: the
    /// oldest pending path leaves after `MAX_DELAY` even mid-burst.
    #[test]
    fn an_endless_stream_still_releases_every_max_delay() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        let mut step = 0u64;
        let mut now = start;
        while now < start + Duration::from_millis(950) {
            debounce.push(PathBuf::from(format!("/vault/{step}.md")), now);
            step += 1;
            now += Duration::from_millis(100);
        }
        assert_eq!(
            debounce.deadline(),
            Some(start + MAX_DELAY),
            "the oldest path caps the wait, not the newest event"
        );

        // One more event arrives right at the cap; the deadline does not move.
        debounce.push(PathBuf::from("/vault/fresh.md"), start + MAX_DELAY);
        let batch = debounce
            .take(start + MAX_DELAY)
            .expect("released at the cap");
        assert!(batch.iter().any(|path| path.ends_with("fresh.md")));
        assert_eq!(debounce.deadline(), None);

        // The next path starts a new window of its own.
        let later = start + MAX_DELAY + Duration::from_millis(100);
        debounce.push(PathBuf::from("/vault/next.md"), later);
        assert_eq!(debounce.deadline(), Some(later + QUIET));
    }

    #[test]
    fn a_single_event_is_its_own_batch() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        assert_eq!(debounce.deadline(), None);

        debounce.push(PathBuf::from("/vault/one.md"), start);
        assert_eq!(debounce.deadline(), Some(start + QUIET));
        assert_eq!(
            debounce.take(start + QUIET),
            Some(paths(&["/vault/one.md"]))
        );
    }

    /// The same path twice in a burst — a note rewritten in place — is one
    /// entry, because the tree only needs to know that it is worth a look.
    #[test]
    fn repeated_paths_collapse_into_one_entry() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        for step in 0..5u64 {
            debounce.push(
                PathBuf::from("/vault/twice.md"),
                start + Duration::from_millis(step),
            );
        }
        assert_eq!(
            debounce.take(start + Duration::from_millis(4) + QUIET),
            Some(paths(&["/vault/twice.md"]))
        );
    }

    /// The handshake between the debounce thread and the UI task: a wake from
    /// another thread reaches a parked waiter, and a wake that happened before
    /// the wait is not lost.
    #[test]
    fn a_wake_from_another_thread_reaches_a_parked_waiter() {
        let wakeup = Arc::new(Wakeup::default());
        let from_thread = Arc::clone(&wakeup);
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            from_thread.wake();
        });

        let mut wait = Box::pin(wakeup.wait());
        let mut cx = Context::from_waker(Waker::noop());
        let deadline = Instant::now() + Duration::from_secs(5);
        while wait.as_mut().poll(&mut cx).is_pending() {
            assert!(
                Instant::now() < deadline,
                "a wake from another thread never reached the waiter"
            );
            thread::sleep(Duration::from_millis(5));
        }
        thread.join().unwrap();

        // Already-armed wake: the next wait returns at once.
        wakeup.wake();
        assert!(Box::pin(wakeup.wait()).as_mut().poll(&mut cx).is_ready());
    }
}
